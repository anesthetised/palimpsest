use palimpsest::{Assessment, Claim, Observation, Store, embedding::Hashed};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn command(path: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_palimpsest"));
    cmd.arg("--store").arg(path).args(["--idle-seconds", "1"]);
    cmd
}

#[test]
fn offline_actions_never_create_a_missing_store() {
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("missing");
    for action in ["forget", "recover"] {
        let out = command(&path).args([action, "absent"]).output().unwrap();
        assert!(!out.status.success());
        assert!(!path.try_exists().unwrap());
    }
}

fn report(text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: "message".into(),
        reported_by: "dispatch".into(),
        occurred_at: None,
    }
}

fn check_reads(path: &Path, id: &str, plan: &str, visible: &str) {
    let clean = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        for secret in [id, plan, "amber", "indigo", "hidden-plan"] {
            assert!(!text.contains(secret));
        }
    };
    let mut child = command(path)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut rpc = |id: u64, method: &str, params: Value| {
        let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
        if id != 0 {
            msg["id"] = json!(id);
        }
        writeln!(child.stdin.as_mut().unwrap(), "{msg}").unwrap();
        if id == 0 {
            return Value::Null;
        }
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        clean(line.as_bytes());
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id);
        assert!(reply.get("error").is_none());
        reply["result"].clone()
    };
    rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"check","version":"1"}}),
    );
    rpc(0, "notifications/initialized", json!({}));
    let list = rpc(2, "tools/list", json!({}));
    for tool in list["tools"].as_array().unwrap() {
        assert!(!matches!(tool["name"].as_str(), Some("forget" | "recover")));
    }
    for (n, name, arg, arguments) in [
        (3, "get", id, json!({"id":id})),
        (4, "get", plan, json!({"id":plan})),
        (5, "recall", "cargo", json!({"query":"cargo"})),
        (6, "resolve", "hidden-plan", json!({"key":"hidden-plan"})),
    ] {
        let out = command(path).args([name, arg]).output().unwrap();
        clean(&out.stdout);
        clean(&out.stderr);
        let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mcp = rpc(n, "tools/call", json!({"name":name,"arguments":arguments}));
        let data = &mcp["structuredContent"];
        assert_eq!(out.status.success(), name != "get");
        assert_eq!(*data, cli[if name == "get" { "error" } else { "ok" }]);
        match name {
            "get" => assert_eq!(data["code"], "invalid_input"),
            "recall" => assert_eq!(data["hits"][0]["id"], visible),
            _ => assert_eq!(data["versions"], json!([])),
        }
    }
    let out = child.wait_with_output().unwrap();
    clean(&out.stderr);
    assert!(out.status.success());

    // Let the auto-started owner release the store before offline recovery.
    let lock = std::fs::File::open(path.join("owner.lock")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("waiting for the idle owner to release the store: {e}"),
        }
    }
}

#[test]
fn visibility_requires_a_current_preview_and_stays_local_to_the_cli() {
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path();
    let mut store = Store::open(path, Hashed).unwrap();
    let mut ns = store.namespace("default").unwrap();
    let id = ns.observe(report("cargo amber"), None).unwrap();
    let visible = ns.observe(report("cargo arrived"), None).unwrap();
    drop(store);

    let foreign = command(path)
        .args(["--namespace", "other", "forget", &id])
        .output()
        .unwrap();
    assert!(!foreign.status.success());

    let change = |action: &str, confirm: Option<&str>, affected: usize| {
        let mut cmd = command(path);
        cmd.args([action, &id]);
        if let Some(token) = confirm {
            cmd.args(["--confirm", token]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        let token = reply["ok"]["token"].as_str().unwrap();
        assert!(!token.is_empty());
        assert_eq!(
            reply,
            json!({"ok":{"affected":affected,"token":token,"applied":confirm.is_some()}})
        );
        token.to_owned()
    };
    let stale = change("forget", None, 1);
    let apply = || {
        command(path)
            .args(["forget", &id, "--confirm", &stale])
            .output()
            .unwrap()
    };
    let mut store = Store::open(path, Hashed).unwrap();
    let busy = apply();
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("owner"));
    let plan = store
        .namespace("default")
        .unwrap()
        .derive(
            "hidden-plan",
            Claim {
                text: "cargo indigo".into(),
                author: "planner".into(),
                premises: vec![id.clone()],
                assessment: Assessment::Unassessed,
            },
        )
        .unwrap();
    drop(store);
    assert!(!apply().status.success());

    let token = change("forget", None, 2);
    change("forget", Some(&token), 2);
    check_reads(path, &id, &plan, &visible);
    let token = change("recover", None, 2);
    change("recover", Some(&token), 2);
    let mut store = Store::open(path, Hashed).unwrap();
    let ns = store.namespace("default").unwrap();
    ns.get(&id).unwrap();
    ns.get(&plan).unwrap();
}
