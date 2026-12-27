use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

pub fn connect(dir: &Path) -> UnixStream {
    let mut socket = UnixStream::connect(dir.join("owner.sock")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(socket, "{}", json!({"protocol":1})).unwrap();
    let mut line = String::new();
    BufReader::new(&socket).read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        json!({"protocol":1,"release":env!("CARGO_PKG_VERSION")})
    );
    socket
}
