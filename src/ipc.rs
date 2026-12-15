use crate::command::{Reply, Request};
use palimpsest::Store;
use rustix::process::geteuid;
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
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    time::{sleep, timeout},
};

const MAX: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(10);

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

async fn read_frame(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
    let mut frame = Vec::new();
    BufReader::new(stream.take((MAX + 1) as u64))
        .read_until(b'\n', &mut frame)
        .await?;
    if frame.len() > MAX || frame.last() != Some(&b'\n') {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(frame)
}

async fn handle(mut stream: UnixStream, store: &mut Store) -> io::Result<()> {
    let bytes = read_frame(&mut stream).await?;
    let reply = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => match request.execute(store) {
            Ok(value) => Reply::Ok(value),
            Err(err) => err.into(),
        },
        Err(_) => Reply::Error(json!({"code":"invalid_request"})),
    };
    let mut frame = serde_json::to_vec(&reply)?;
    if frame.len() >= MAX {
        frame = serde_json::to_vec(&Reply::Error(json!({"code":"response_too_large"})))?;
    }
    frame.push(b'\n');
    stream.write_all(&frame).await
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
    async fn connect(&self) -> io::Result<UnixStream> {
        let socket = self.dir.join("owner.sock");
        let mut started = false;
        loop {
            match UnixStream::connect(&socket).await {
                Ok(stream) => return verified(stream),
                Err(e)
                    if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {}
                Err(e) => return Err(e),
            }
            if !started {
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
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                started = true;
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn call(&self, operation: crate::command::Operation) -> io::Result<Reply> {
        let mut frame = serde_json::to_vec(&Request {
            namespace: self.namespace.clone(),
            operation,
        })?;
        if frame.len() >= MAX {
            return Err(ErrorKind::InvalidInput.into());
        }
        frame.push(b'\n');
        timeout(WAIT, async {
            let mut stream = self.connect().await?;
            stream.write_all(&frame).await?;
            let reply = read_frame(&mut stream).await?;
            Ok(serde_json::from_slice(&reply)?)
        })
        .await
        .map_err(|_| io::Error::from(ErrorKind::TimedOut))?
    }
}
