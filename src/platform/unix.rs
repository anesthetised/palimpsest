use rustix::process::geteuid;
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

pub(crate) fn create_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

pub(crate) fn check_dir(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != geteuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(super::denied());
    }
    Ok(())
}

pub(crate) fn regular_size(path: &Path) -> io::Result<u64> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != geteuid().as_raw() {
        return Err(super::denied());
    }
    Ok(m.len())
}

pub(crate) fn create_file(path: &Path) -> io::Result<File> {
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub(crate) fn lock_file(dir: &Path, create: bool) -> io::Result<File> {
    File::options()
        .create(create)
        .truncate(false)
        .read(true)
        .write(create)
        .open(dir.join("owner.lock"))
}

pub(crate) fn database_path(dir: &Path) -> io::Result<std::path::PathBuf> {
    Ok(dir.canonicalize()?.join("memory.db"))
}
