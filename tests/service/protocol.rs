use super::{cli, common, mcp, owner, report};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

fn read_json(reader: &mut impl BufRead) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn with_peer(
    listener: &UnixListener,
    respond: impl FnOnce(BufReader<UnixStream>) + Send,
    call: impl FnOnce() -> Value,
) -> Value {
    listener.set_nonblocking(true).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(10);
            let socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("missing connection: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut reader = BufReader::new(socket);
            assert_eq!(read_json(&mut reader), json!({"protocol":1}));
            respond(reader);
        });
        let result = call();
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        result
    })
}

fn reject(listener: &UnixListener, reply: &str, call: impl FnOnce() -> Value) -> Value {
    with_peer(
        listener,
        |mut reader| {
            reader.get_mut().write_all(reply.as_bytes()).unwrap();
            if !reply.ends_with('\n') {
                reader.get_ref().shutdown(Shutdown::Write).unwrap();
            }
            // Even a pipelined operation would be visible in the same reader.
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
            assert!(rest.is_empty());
        },
        call,
    )
}

#[test]
fn cli_and_live_mcp_check_each_new_owner_before_sending_any_operation() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    let first = owner(path);
    let mut rpc = mcp(path);
    let read = json!({"name":"get","arguments":{"id":"absent"}});
    let write = json!({"name":"observe","arguments":report()});
    let result = rpc(2, "tools/call", read.clone());
    assert_eq!(result["structuredContent"]["code"], "invalid_input");
    drop(first);
    let socket = path.join("owner.sock");
    std::fs::remove_file(&socket).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();

    // The pre-handshake owner rejects a greeting as an invalid Request.
    let legacy = "{\"error\":{\"code\":\"invalid_request\"}}\n";
    let error = reject(&listener, legacy, || cli(path, "observe", &report()));
    let error = &error["error"];
    assert_eq!(error["code"], "incompatible_owner");
    assert!(error["message"].as_str().unwrap().contains("Restart"));
    assert_eq!(error["client_protocol"], 1);
    assert!(error["owner_release"].is_null());
    let result = reject(&listener, legacy, || rpc(3, "tools/call", read));
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"], *error);
    let mismatch = "{\"protocol\":2,\"release\":\"1.2.3\"}\n";
    let result = reject(&listener, mismatch, || rpc(4, "tools/call", write.clone()));
    let err = &result["structuredContent"];
    assert_eq!(err["code"], "incompatible_owner");
    assert_eq!(err["owner_protocol"], 2);
    assert_eq!(err["owner_release"], "1.2.3");
    for reply in [
        "{\n",
        "{\"protocol\":1}\n",
        "{\"protocol\":1,\"release\":\"\"}\n",
        "[1,\"1.2.3\"]\n",
        "{\"protocol\":1,\"release\":\"1.2.3\",\"protocol\":2}\n",
    ] {
        let result = reject(&listener, reply, || cli(path, "observe", &report()));
        assert_eq!(result["error"], *error);
    }
    // A plausible but unterminated greeting is still a broken connection.
    let result = reject(&listener, "{\"protocol\":1,\"release\":\"1.2.3\"}", || {
        rpc(5, "tools/call", write.clone())
    });
    assert_eq!(result["structuredContent"]["code"], "transport_error");

    let oversized = format!("{}\n", " ".repeat(1024 * 1024));
    let result = reject(&listener, &oversized, || {
        rpc(6, "tools/call", write.clone())
    });
    assert_eq!(result["structuredContent"]["code"], "transport_error");

    drop(listener);
    let _next = owner(path);
    let result = rpc(7, "tools/call", write);
    assert!(result["structuredContent"]["id"].is_string());
}

#[test]
fn compatibility_follows_the_connection_even_if_the_socket_path_changes() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    let mut rpc = mcp(path);
    let socket = path.join("owner.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let result = with_peer(
        &listener,
        |mut reader| {
            std::fs::remove_file(&socket).unwrap();
            let replacement = UnixListener::bind(&socket).unwrap();
            writeln!(
                reader.get_mut(),
                "{}",
                json!({"protocol":1,"release":"9.9.9"})
            )
            .unwrap();
            let request = read_json(&mut reader);
            assert_eq!(request["operation"]["op"], "context");
            writeln!(reader.get_mut(), "{}", json!({"ok":{"complete":true}})).unwrap();
            replacement.set_nonblocking(true).unwrap();
            assert_eq!(
                replacement.accept().unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        },
        || {
            rpc(
                2,
                "tools/call",
                json!({"name":"context","arguments":{"ids":["example"]}}),
            )
        },
    );
    assert_eq!(result["structuredContent"]["complete"], true);
}

#[test]
fn rejected_or_interrupted_clients_leave_no_record_or_receipt() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    let _owner = owner(path);
    let write = json!({"namespace":"default","operation":{"op":"observe","args":report()}});
    let socket = path.join("owner.sock");
    for first in [
        write.clone(),
        json!({"protocol":1,"extra":true}),
        json!([1]),
    ] {
        let mut conn = UnixStream::connect(&socket).unwrap();
        writeln!(conn, "{first}").unwrap();
        let reply = read_json(&mut BufReader::new(conn));
        assert_eq!(reply["error"]["code"], "incompatible_owner");
        assert_eq!(reply["error"]["owner_release"], env!("CARGO_PKG_VERSION"));
    }
    let mut conn = UnixStream::connect(&socket).unwrap();
    // Even a complete request queued behind a mismatched hello cannot run.
    conn.write_all(format!("{{\"protocol\":2}}\n{write}\n").as_bytes())
        .unwrap();
    let hello = read_json(&mut BufReader::new(conn));
    assert_eq!(hello["protocol"], 1);
    drop(common::connect(path));
    let mut conn = common::connect(path);
    write!(conn, "{write}").unwrap();
    drop(conn);
    assert_eq!(cli(path, "timeline", &Value::Null)["ok"]["hits"], json!([]));
    let mut fresh = report();
    fresh["report"]["text"] = json!("Due Monday");
    assert!(cli(path, "observe", &fresh)["ok"]["id"].is_string());
}

#[test]
fn cli_and_mcp_report_an_incompatible_store_when_auto_start_fails() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    assert!(
        super::command(path, "init")
            .output()
            .unwrap()
            .status
            .success()
    );
    let file = path.join("memory.db");
    {
        let db =
            yantrikdb::YantrikDB::new(file.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        db.conn()
            .execute(
                "UPDATE meta SET value = '57' WHERE key = 'schema_version'",
                [],
            )
            .unwrap();
    }
    let before = std::fs::read(&file).unwrap();
    let error = &cli(path, "recall", &json!("Friday"))["error"];
    assert_eq!(error["code"], "incompatible_store");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("export") && message.contains("restore"));
    let mut rpc = mcp(path);
    let response = rpc(
        2,
        "tools/call",
        json!({"name":"observe","arguments":report()}),
    );
    assert_eq!(response["isError"], true);
    assert_eq!(response["structuredContent"], *error);
    assert!(!path.join("owner.sock").exists());
    assert!(before == std::fs::read(file).unwrap());
}
