use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
type Connection = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Connection = std::fs::File;

#[cfg(unix)]
pub fn open(dir: &Path) -> Connection {
    let socket = Connection::connect(dir.join("owner.sock")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    socket
}

#[cfg(windows)]
pub fn open(dir: &Path) -> Connection {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

    let name = palimpsest::platform::pipe_name(dir).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Connection::options()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&name)
        {
            Ok(pipe) => return pipe,
            Err(e)
                if Instant::now() < deadline
                    && (e.kind() == std::io::ErrorKind::NotFound
                        || e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)) =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("missing pipe: {e}"),
        }
    }
}

pub fn connect(dir: &Path) -> Connection {
    let mut socket = open(dir);
    writeln!(socket, "{}", json!({"protocol":1})).unwrap();
    let mut line = String::new();
    BufReader::new(&socket).read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        json!({"protocol":1,"release":env!("CARGO_PKG_VERSION")})
    );
    socket
}
