use palimpsest::platform::{pipe_name, private_security, verify_owner, verify_token};
use std::{
    io::{self, ErrorKind},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command},
    ptr::null_mut,
};
use tokio::{
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    time::sleep,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, GetLastError,
    },
    Security::{RevertToSelf, TOKEN_QUERY},
    Storage::FileSystem::SECURITY_IDENTIFICATION,
    System::{
        Pipes::ImpersonateNamedPipeClient,
        Threading::{
            CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, GetCurrentThread, OpenThreadToken,
        },
    },
};

pub(super) type ClientStream = NamedPipeClient;
pub(super) type ServerStream = NamedPipeServer;

fn instance(name: &str, first: bool) -> io::Result<ServerStream> {
    let mut security = private_security(false)?;
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true)
        // Allow one full reply even if the client stops reading. DisconnectNamedPipe
        // would discard unread bytes, and FlushFileBuffers could block indefinitely.
        .out_buffer_size(super::MAX as u32);
    // SAFETY: the owner-only descriptor and its attributes outlive CreateNamedPipeW.
    unsafe { options.create_with_security_attributes_raw(name, security.as_mut_ptr()) }
}

pub(super) struct Listener {
    name: String,
    pending: ServerStream,
}

impl Listener {
    pub(super) fn bind(dir: &Path) -> io::Result<Self> {
        let name = pipe_name(dir)?;
        let pending = instance(&name, true)?;
        Ok(Self { name, pending })
    }

    pub(super) async fn accept(&mut self) -> io::Result<ServerStream> {
        loop {
            let result = self.pending.connect().await;
            // Keep the name continuously held, including when a client opened
            // and closed its end before ConnectNamedPipe ran.
            let next = instance(&self.name, false)?;
            let connected = std::mem::replace(&mut self.pending, next);
            match result {
                Ok(()) => return Ok(connected),
                Err(e)
                    if matches!(
                        e.raw_os_error().map(|code| code as u32),
                        Some(ERROR_NO_DATA | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

// Named pipes identify the writer of the last read. Query the actual token
// without relying on process IDs. Never yield or run user code while impersonating.
pub(super) fn verify_writer(stream: &ServerStream) -> io::Result<()> {
    let mut token = null_mut();
    // SAFETY: the connected server handle stays live, and a successful
    // OpenThreadToken returns a fresh, owned handle. OpenAsSelf allows querying
    // an identification-only token. Revert on both success and failure.
    let token = unsafe {
        if ImpersonateNamedPipeClient(stream.as_raw_handle()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token);
        let error = GetLastError();
        if RevertToSelf() == 0 {
            std::process::abort();
        }
        if opened == 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        OwnedHandle::from_raw_handle(token)
    };
    verify_token(token.as_raw_handle())
}

pub(super) async fn connect(dir: &Path) -> io::Result<Option<ClientStream>> {
    let name = pipe_name(dir)?;
    let mut options = ClientOptions::new();
    options.security_qos_flags(SECURITY_IDENTIFICATION);
    loop {
        match options.open(&name) {
            Ok(stream) => {
                verify_owner(stream.as_raw_handle())?;
                return Ok(Some(stream));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            // A busy owner is present. Wait within the original call deadline
            // without starting another process or retrying any operation.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => sleep(super::RETRY).await,
            Err(e) => return Err(e),
        }
    }
}

pub(super) fn spawn(command: &mut Command) -> io::Result<Child> {
    command
        .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
        .spawn()
}
