use crate::command::{Reply, Request};
pub use palimpsest::platform::private_dir;
use palimpsest::{Error, Store};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    time::{sleep, timeout},
};

#[cfg_attr(unix, path = "ipc/unix.rs")]
#[cfg_attr(windows, path = "ipc/windows.rs")]
mod transport;

const MAX: usize = 1024 * 1024;
// Only the spawned child reports this status. A competing starter that lost
// ownership must keep waiting for the winning owner as usual.
pub const INCOMPATIBLE_STORE: u8 = 3;
const WAIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(25);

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

fn frame(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

async fn read_frame<S: AsyncRead + Unpin>(stream: &mut BufReader<S>) -> io::Result<Vec<u8>> {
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

async fn handle(stream: transport::ServerStream, store: &mut Store) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    let owner = OwnerHello {
        protocol: PROTOCOL,
        release: env!("CARGO_PKG_VERSION").into(),
    };
    let hello = read_frame(&mut stream).await?;
    #[cfg(windows)]
    transport::verify_writer(stream.get_ref())?;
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
    #[cfg(windows)]
    transport::verify_writer(stream.get_ref())?;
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
    let mut listener = transport::Listener::bind(dir)?;
    println!("ready");
    loop {
        let stream = match idle {
            Some(d) => match timeout(d, listener.accept()).await {
                Err(_) => break,
                Ok(connection) => connection?,
            },
            None => listener.accept().await?,
        };
        // A disconnected or slow client must not terminate the owner.
        let _ = timeout(WAIT, handle(stream, &mut store)).await;
    }
    #[cfg(unix)]
    listener.cleanup()?;
    Ok(())
}

#[derive(Clone)]
pub struct Client {
    pub dir: PathBuf,
    pub namespace: String,
    pub idle_seconds: u64,
}

impl Client {
    // None means our owner refused the store before binding its endpoint.
    async fn connect(&self) -> io::Result<Option<transport::ClientStream>> {
        let mut refused: Option<mpsc::Receiver<()>> = None;
        loop {
            if let Some(stream) = transport::connect(&self.dir).await? {
                return Ok(Some(stream));
            }
            if let Some(refused) = &refused {
                if refused.try_recv().is_ok() {
                    return Ok(None);
                }
            } else {
                let mut child = transport::spawn(
                    Command::new(std::env::current_exe()?)
                        .arg("--store")
                        .arg(&self.dir)
                        .args(["serve", "--idle-seconds"])
                        .arg(self.idle_seconds.to_string())
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null()),
                )?;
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
            sleep(RETRY).await;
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
