use rustix::process::geteuid;
use std::{
    fs,
    io::{self, ErrorKind},
    os::unix::{fs::FileTypeExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command},
};
use tokio::net::{UnixListener, UnixStream};

pub(super) type ClientStream = UnixStream;
pub(super) type ServerStream = UnixStream;

fn verified(stream: UnixStream) -> io::Result<UnixStream> {
    if stream.peer_cred()?.uid() != geteuid().as_raw() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(stream)
}

pub(super) struct Listener {
    socket: PathBuf,
    listener: UnixListener,
}

impl Listener {
    pub(super) fn bind(dir: &Path) -> io::Result<Self> {
        let socket = dir.join("owner.sock");
        match fs::symlink_metadata(&socket) {
            Ok(m) if m.file_type().is_socket() => fs::remove_file(&socket)?,
            Ok(_) => return Err(io::Error::other("unexpected file at owner socket path")),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(&socket)?;
        Ok(Self { socket, listener })
    }

    pub(super) async fn accept(&mut self) -> io::Result<ServerStream> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            if let Ok(stream) = verified(stream) {
                return Ok(stream);
            }
        }
    }

    pub(super) fn cleanup(self) -> io::Result<()> {
        fs::remove_file(self.socket)
    }
}

pub(super) async fn connect(dir: &Path) -> io::Result<Option<ClientStream>> {
    match UnixStream::connect(dir.join("owner.sock")).await {
        Ok(stream) => verified(stream).map(Some),
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

pub(super) fn spawn(command: &mut Command) -> io::Result<Child> {
    command.process_group(0).spawn()
}
