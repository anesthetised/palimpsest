use crate::command::{Reply, Request};
use palimpsest::{Error, Store};
use rustix::process::geteuid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::{self, DirBuilder},
    io::{self, ErrorKind},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    time::{sleep, timeout},
};

const MAX: usize = 1024 * 1024;
// Only the spawned child reports this status. A competing starter that lost
// ownership must keep waiting for the winning owner as usual.
pub const INCOMPATIBLE_STORE: u8 = 3;
const WAIT: Duration = Duration::from_secs(10);

// Each revision guarantees the full operation set and its semantics (ADR 0013).
const PROTOCOL: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientHello {
    protocol: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerHello {
    protocol: u32,
    release: String,
}

fn parse_hello<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Option<T> {
    // Serde also accepts positional arrays for structs. Require a JSON object.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

fn incompatible_owner(client: Option<u32>, owner: Option<&OwnerHello>) -> Reply {
    Reply::Error(json!({
        "code": "incompatible_owner",
        "message": "Could not agree on a local protocol. Stop the foreground owner or let the \
                    background owner exit. Restart the owner and any MCP clients with the same binary.",
        "client_protocol": client,
        "owner_protocol": owner.map(|o| o.protocol),
        "owner_release": owner.map(|o| &o.release),
    }))
}

pub fn private_dir(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != geteuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "store must be an owner-only directory",
        ));
    }
    Ok(())
}

fn verified(stream: UnixStream) -> io::Result<UnixStream> {
    if stream.peer_cred()?.uid() != geteuid().as_raw() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(stream)
}

fn frame(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

async fn read_frame(stream: &mut BufReader<UnixStream>) -> io::Result<Vec<u8>> {
    let mut frame = Vec::new();
    stream
        .take((MAX + 1) as u64)
        .read_until(b'\n', &mut frame)
        .await?;
    if frame.len() > MAX || frame.last() != Some(&b'\n') {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(frame)
}

async fn handle(stream: UnixStream, store: &mut Store) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    let owner = OwnerHello {
        protocol: PROTOCOL,
        release: env!("CARGO_PKG_VERSION").into(),
    };
    let hello = read_frame(&mut stream).await?;
    let Some(client) = parse_hello::<ClientHello>(&hello) else {
        // A legacy client sends the operation itself as the first frame.
        return stream
            .write_all(&frame(&incompatible_owner(None, Some(&owner)))?)
            .await;
    };
    stream.write_all(&frame(&owner)?).await?;
    if client.protocol != PROTOCOL {
        return Ok(());
    }

    let bytes = read_frame(&mut stream).await?;
    let reply = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => match request.execute(store) {
            Ok(value) => Reply::Ok(value),
            Err(err) => err.into(),
        },
        Err(_) => Reply::Error(json!({"code":"invalid_request"})),
    };
    let mut response = frame(&reply)?;
    if response.len() > MAX {
        response = frame(&Reply::Error(json!({"code":"response_too_large"})))?;
    }
    stream.write_all(&response).await
}

pub async fn serve(
    dir: &Path,
    idle: Option<Duration>,
    mut store: Store,
) -> Result<(), Box<dyn std::error::Error>> {
    let socket = dir.join("owner.sock");
    match fs::symlink_metadata(&socket) {
        Ok(m) if m.file_type().is_socket() => fs::remove_file(&socket)?,
        Ok(_) => return Err("unexpected file at owner socket path".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let listener = UnixListener::bind(&socket)?;
    println!("ready");
    loop {
        let (stream, _) = match idle {
            Some(d) => match timeout(d, listener.accept()).await {
                Err(_) => break,
                Ok(connection) => connection?,
            },
            None => listener.accept().await?,
        };
        if let Ok(stream) = verified(stream) {
            // A disconnected or slow client must not terminate the owner.
            let _ = timeout(WAIT, handle(stream, &mut store)).await;
        }
    }
    fs::remove_file(&socket)?;
    Ok(())
}

#[derive(Clone)]
pub struct Client {
    pub dir: PathBuf,
    pub namespace: String,
    pub idle_seconds: u64,
}

impl Client {
    // None means our owner refused the store before binding a socket.
    async fn connect(&self) -> io::Result<Option<UnixStream>> {
        let socket = self.dir.join("owner.sock");
        let mut refused: Option<mpsc::Receiver<()>> = None;
        loop {
            match UnixStream::connect(&socket).await {
                Ok(stream) => return verified(stream).map(Some),
                Err(e)
                    if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {}
                Err(e) => return Err(e),
            }
            if let Some(refused) = &refused {
                if refused.try_recv().is_ok() {
                    return Ok(None);
                }
            } else {
                let mut child = Command::new(std::env::current_exe()?)
                    .arg("--store")
                    .arg(&self.dir)
                    .args(["serve", "--idle-seconds"])
                    .arg(self.idle_seconds.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()?;
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    if let Ok(status) = child.wait()
                        && status.code() == Some(i32::from(INCOMPATIBLE_STORE))
                    {
                        let _ = tx.send(());
                    }
                });
                refused = Some(rx);
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn call(&self, operation: crate::command::Operation) -> io::Result<Reply> {
        let request = frame(&Request {
            namespace: self.namespace.clone(),
            operation,
        })?;
        if request.len() > MAX {
            return Err(ErrorKind::InvalidInput.into());
        }
        timeout(WAIT, async {
            let Some(stream) = self.connect().await? else {
                return Ok(Error::IncompatibleStore.into());
            };
            let mut stream = BufReader::new(stream);
            stream
                .write_all(&frame(&ClientHello { protocol: PROTOCOL })?)
                .await?;
            let hello = read_frame(&mut stream).await?;
            let owner = parse_hello::<OwnerHello>(&hello).filter(|o| {
                (1..=128).contains(&o.release.len())
                    && o.release
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            });
            if owner.as_ref().is_none_or(|o| o.protocol != PROTOCOL) {
                return Ok(incompatible_owner(Some(PROTOCOL), owner.as_ref()));
            }

            stream.write_all(&request).await?;
            let reply = read_frame(&mut stream).await?;
            Ok(serde_json::from_slice(&reply)?)
        })
        .await
        .map_err(|_| io::Error::from(ErrorKind::TimedOut))?
    }
}
