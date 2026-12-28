//! Publish completed snapshots within a trusted local parent directory.
use super::Result;
use crate::Error;
use crate::platform;
#[cfg(unix)]
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn file(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(path, platform::create_file, |_, mut file| {
        file.write_all(bytes).map_err(Error::Io)?;
        file.sync_all().map_err(Error::Io)
    })
}

pub(super) fn directory(path: &Path, build: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    publish(path, platform::create_dir, |tmp, ()| {
        build(tmp)?;
        sync_directory(tmp).map_err(Error::Io)
    })
}

fn sync_directory(path: &Path) -> io::Result<()> {
    for entry in path.read_dir()? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            sync_directory(&entry.path())?;
        } else if kind.is_file() {
            File::options()
                .read(true)
                .write(cfg!(windows))
                .open(entry.path())?
                .sync_all()?;
        } else {
            return Err(io::Error::other("unexpected file in staged store"));
        }
    }
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    Ok(())
}

struct Pending<'a>(Option<&'a Path>);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            if path.is_dir() {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn publish<T>(
    path: &Path,
    create: impl Fn(&Path) -> io::Result<T>,
    populate: impl FnOnce(&Path, T) -> Result<()>,
) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Fail before rebuilding an index if the destination is already taken.
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(Error::Io(e)),
        Ok(_) => return Err(Error::Invalid("snapshot destination already exists")),
    }
    let parent = path
        .parent()
        .ok_or(Error::Invalid("invalid snapshot destination"))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    #[cfg(unix)]
    let dir = File::open(parent).map_err(Error::Io)?;
    for _ in 0..128 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!(".palimpsest-{}-{id}", std::process::id());
        if path
            .file_name()
            .is_some_and(|dest| dest.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let tmp = parent.join(name);
        let item = match create(&tmp) {
            Ok(item) => item,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(e)),
        };
        let mut pending = Pending(Some(&tmp));
        populate(&tmp, item)?;
        // The destination may have appeared while we were building.
        #[cfg(windows)]
        platform::publish(&tmp, path).map_err(Error::Io)?;
        #[cfg(unix)]
        renameat_with(CWD, &tmp, CWD, path, RenameFlags::NOREPLACE)
            .map_err(|e| Error::Io(e.into()))?;
        pending.0 = None;
        #[cfg(windows)]
        return Ok(());
        #[cfg(unix)]
        return dir.sync_all().map_err(|e| {
            Error::Io(io::Error::new(
                e.kind(),
                format!("snapshot published but parent directory sync failed ({e})"),
            ))
        });
    }
    Err(Error::Invalid("no free snapshot staging path"))
}
