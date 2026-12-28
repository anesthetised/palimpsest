//! Shared filesystem checks for the CLI, store and local transport.
use std::io::{self, ErrorKind};
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Create a private directory, or verify an existing one without changing it.
pub fn private_dir(path: &Path) -> io::Result<()> {
    match create_dir(path) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    check_dir(path)
}

fn denied() -> io::Error {
    io::Error::new(
        ErrorKind::PermissionDenied,
        "store must be an owner-only directory with private files",
    )
}
