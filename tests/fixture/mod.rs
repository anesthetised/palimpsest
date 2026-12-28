use std::path::{Path, PathBuf};

pub struct PrivateDir {
    root: tempfile::TempDir,
    path: PathBuf,
}

impl PrivateDir {
    pub fn path(&self) -> &Path {
        &self.path
    }

    // Some tests check that all handles are released before dropping the fixture.
    #[allow(dead_code)]
    pub fn close(self) -> std::io::Result<()> {
        self.root.close()
    }
}

// Use the same access controls as a new store, regardless of the temp
// directory's inherited permissions. Exercise SQLite URI escaping as well.
pub fn private() -> PrivateDir {
    // Keep Unix socket paths below the system limit even with a long TMPDIR.
    #[cfg(unix)]
    let root = tempfile::tempdir_in("/tmp").unwrap();
    #[cfg(windows)]
    let root = tempfile::tempdir().unwrap();
    let name = if cfg!(windows) {
        "test % # 東京"
    } else {
        "test %?# 東京"
    };
    let path = root.path().join(name);
    palimpsest::platform::private_dir(&path).unwrap();
    PrivateDir { root, path }
}
