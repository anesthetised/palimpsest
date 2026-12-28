use std::path::Path;

#[cfg(unix)]
pub fn set_shared(path: &Path, shared: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if shared { 0o755 } else { 0o700 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(windows)]
pub fn set_shared(path: &Path, shared: bool) {
    // The numeric SID for Everyone works on non-English Windows.
    let args = if shared {
        ["/grant", "*S-1-1-0:(RX)"]
    } else {
        ["/remove:g", "*S-1-1-0"]
    };
    let out = std::process::Command::new("icacls.exe")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}
