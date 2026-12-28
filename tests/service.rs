#[path = "fixture/access.rs"]
mod access;
mod common;
#[path = "service/decisions.rs"]
mod decisions;
mod fixture;
#[path = "service/fresh.rs"]
mod fresh;
#[path = "service/protocol.rs"]
mod protocol;

use fixture::private;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn command(path: &Path, op: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_palimpsest"));
    cmd.arg("--store").arg(path).arg(op);
    if op != "serve" {
        cmd.args(["--idle-seconds", "1"]);
    }
    cmd
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        // Only MCP uses piped stdin. Send EOF and let it flush its coverage
        // profile. Store owners must still be killed to simulate a crash.
        let graceful = self.0.stdin.take().is_some() && !std::thread::panicking();
        if graceful {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                match self.0.try_wait() {
                    Ok(Some(status)) => {
                        assert!(status.success(), "MCP exited with {status}");
                        return;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                    Err(_) => break,
                }
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
        assert!(!graceful, "MCP failed to shut down after EOF");
    }
}

fn owner(dir: &Path) -> Process {
    let mut proc = Process(
        command(dir, "serve")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = String::new();
    BufReader::new(proc.0.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready");
    proc
}

// Unlike the crash tests, let the auto-started owner exit normally so it
// flushes its coverage profile, including dispatch of CLI and MCP requests.
fn wait_for_idle_shutdown(path: &Path) {
    let lock = std::fs::File::open(path.join("owner.lock")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => panic!("waiting for the idle owner to release the store: {err}"),
        }
    }
    assert_endpoint_gone(path);
}

fn assert_endpoint_gone(path: &Path) {
    #[cfg(unix)]
    assert!(!path.join("owner.sock").exists());
    #[cfg(windows)]
    {
        let name = palimpsest::platform::pipe_name(path).unwrap();
        // The last overlapped I/O may finish just after the lock is released.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let result = std::fs::File::open(&name);
            if matches!(&result, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                break;
            }
            assert!(Instant::now() < deadline, "pipe still present: {result:?}");
            drop(result);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn cli(dir: &Path, op: &str, data: &Value) -> Value {
    let mut cmd = command(dir, op);
    if let Some(arg) = data.as_str() {
        cmd.arg(arg);
    }
    let mut proc = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !data.is_string() {
        serde_json::to_writer(proc.stdin.take().unwrap(), data).unwrap();
    }
    let out = proc.wait_with_output().unwrap();
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.success(), value.get("ok").is_some());
    value
}

fn report() -> Value {
    json!({"request_id":"r1","report":{"origin":"msg1","reported_by":"dispatch","text":"Due Friday"}})
}

fn claim(origin: &Value) -> Value {
    json!({"request_id":"r2","key":"plan","claim":{"author":"planner","text":"Ship Friday","premises":[origin],"assessment":"unassessed"}})
}

#[test]
fn disconnected_client_can_recover_after_owner_crash() {
    let dir = private();
    let store = dir.path().join("store");
    let path = store.as_path();
    let first = owner(path);
    let source = cli(path, "observe", &report());
    let body = claim(&source["ok"]["id"]);
    let mut socket = common::connect(path);
    writeln!(
        socket,
        "{}",
        json!({"namespace":"default","operation":{"op":"derive","args":body}})
    )
    .unwrap();
    // Wait for the first byte so the write has committed, then lose the
    // entire useful response (including the ID) before the client sees it.
    let mut prefix = [0; 1];
    socket.read_exact(&mut prefix).unwrap();
    assert_eq!(prefix, b"{"[..]);
    drop(socket);
    let before = cli(path, "resolve", &json!("plan"));
    let id = before["ok"]["versions"][0]["id"].as_str().unwrap();
    drop(first);
    let _second = owner(path);
    assert_eq!(cli(path, "derive", &body)["ok"]["id"], id);
    assert_eq!(
        cli(path, "history", &json!(id))["ok"]["versions"],
        json!([id])
    );
    let mut stale = body.clone();
    stale["request_id"] = json!("r3");
    assert_eq!(cli(path, "derive", &stale)["error"]["actual"], json!([id]));
    stale["request_id"] = json!("r2");
    stale["claim"]["text"] = json!("changed");
    assert_eq!(
        cli(path, "derive", &stale)["error"]["code"],
        "request_mismatch"
    );
}

fn mcp(path: &Path) -> impl FnMut(u64, &str, Value) -> Value {
    initialized(path, false).1
}

fn initialized(
    path: &Path,
    allow_call_errors: bool,
) -> (Value, impl FnMut(u64, &str, Value) -> Value) {
    let mut child = Process(
        command(path, "mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut rpc = move |id: u64, method: &str, params: Value| -> Value {
        let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
        if id != 0 {
            msg["id"] = json!(id);
        }
        writeln!(child.0.stdin.as_mut().unwrap(), "{msg}").unwrap();
        if id == 0 {
            return Value::Null;
        }
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], id);
        if allow_call_errors && method == "tools/call" && response.get("error").is_some() {
            return json!({"error":response["error"]});
        }
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    };
    let info = rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"check","version":"1"}}),
    );
    assert_eq!(info["serverInfo"]["name"], "palimpsest");
    rpc(0, "notifications/initialized", json!({}));
    (info, rpc)
}

#[test]
fn lost_cli_revision_replays_over_mcp_after_owner_restart() {
    let dir = private();
    let path = dir.path().join("store");
    let first = owner(&path);
    let report = cli(&path, "observe", &report());
    let mut revision = claim(&report["ok"]["id"]);
    let original = cli(&path, "derive", &revision);
    let old = &original["ok"]["id"];
    revision["request_id"] = json!("r3");
    revision["expected"] = json!([old]);
    revision["claim"]["text"] = json!("Ship before noon");

    // Discard the entire CLI reply. The exit status confirms commit without
    // giving the caller an ID to use on the retry.
    let mut writer = command(&path, "revise")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    serde_json::to_writer(writer.stdin.take().unwrap(), &revision).unwrap();
    assert!(writer.wait().unwrap().success());
    drop(first);

    let _second = owner(&path);
    let before = cli(&path, "resolve", &json!("plan"));
    let versions = before["ok"]["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    let new = &versions[0]["id"];
    assert!(new.is_string() && new != old);
    assert_eq!(versions[0]["claim"], revision["claim"]);
    let mut rpc = mcp(&path);
    let mut retry = |id, args| rpc(id, "tools/call", json!({"name":"revise","arguments":args}));
    assert_eq!(retry(2, revision.clone())["structuredContent"]["id"], *new);
    let mut changed = revision.clone();
    changed["claim"]["premises"] = json!([old]);
    let error = retry(3, changed);
    assert_eq!(error["isError"], true);
    assert_eq!(error["structuredContent"]["code"], "request_mismatch");
    assert_eq!(retry(4, revision)["structuredContent"]["id"], *new);
    assert_eq!(cli(&path, "resolve", &json!("plan")), before);
    assert_eq!(
        cli(&path, "history", new)["ok"]["versions"],
        json!([new, old])
    );
}

#[test]
fn mcp_and_cli_share_request_ids_and_claim_versions() {
    let dir = private();
    let store = dir.path().join("store");
    let path = store.as_path();
    let first = cli(path, "observe", &report());
    let mut rpc = mcp(path);
    let tools = rpc(2, "tools/list", json!({}));
    let names = tools["tools"].as_array().unwrap();
    assert_eq!(names.len(), 14);
    for name in [
        "recall", "timeline", "discover", "get", "resolve", "history", "explain", "review",
        "impact", "context", "score",
    ] {
        let tool = names.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
    }
    let replay = rpc(
        3,
        "tools/call",
        json!({"name":"observe","arguments":report()}),
    );
    assert_eq!(replay["structuredContent"], first["ok"]);
    let body = claim(&first["ok"]["id"]);
    let created = rpc(4, "tools/call", json!({"name":"derive","arguments":body}));
    let old = &created["structuredContent"]["id"];
    assert!(old.is_string());
    let update = json!({"request_id":"r3","claim":body["claim"],"key":"plan","expected":[old]});
    let changed = rpc(5, "tools/call", json!({"name":"revise","arguments":update}));
    let new = &changed["structuredContent"]["id"];
    assert!(new.is_string());
    assert_eq!(cli(path, "revise", &update)["ok"]["id"], *new);
    let versions = rpc(
        6,
        "tools/call",
        json!({"name":"resolve","arguments":{"key":"plan"}}),
    );
    assert_eq!(versions["structuredContent"]["versions"][0]["id"], *new);
    let history = rpc(
        7,
        "tools/call",
        json!({"name":"history","arguments":{"id":new}}),
    );
    assert_eq!(history["structuredContent"]["versions"], json!([new, old]));
    let evidence = rpc(
        8,
        "tools/call",
        json!({"name":"explain","arguments":{"id":old}}),
    );
    assert_eq!(
        evidence["structuredContent"]["explanation"]["origins"],
        json!(["msg1"])
    );
    let source = &first["ok"]["id"];
    let bundle = rpc(
        110,
        "tools/call",
        json!({"name":"context","arguments":{"ids":[old,source]}}),
    );
    let page = &bundle["structuredContent"];
    assert_eq!(page["complete"], true);
    assert_eq!(page["items"].as_array().unwrap().len(), 3);
    let from_cli = command(path, "context")
        .args([old.as_str().unwrap(), source.as_str().unwrap()])
        .output()
        .unwrap();
    assert!(from_cli.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&from_cli.stdout).unwrap()["ok"],
        *page
    );
    let small = rpc(
        111,
        "tools/call",
        json!({"name":"context","arguments":{"ids":[old],"max_bytes":256}}),
    );
    let small = &small["structuredContent"];
    assert_eq!(small["complete"], false);
    assert!(serde_json::to_vec(small).unwrap().len() <= 256);
    let invalid = rpc(
        112,
        "tools/call",
        json!({"name":"context","arguments":{"ids":[]}}),
    );
    assert_eq!(invalid["structuredContent"]["code"], "invalid_input");
    let impact = rpc(
        100,
        "tools/call",
        json!({"name":"impact","arguments":{"id":source}}),
    );
    assert_eq!(
        impact["structuredContent"],
        cli(path, "impact", source)["ok"]
    );
    assert_eq!(
        impact["structuredContent"],
        json!({
            "namespace":"default", "premise_id":source, "complete":true,
            "dependents":[{"id":new,"key":"plan","path":[new, source]}]
        })
    );
    let err = rpc(
        9,
        "tools/call",
        json!({"name":"observe","arguments":{"request_id":"r2","report":report()["report"]}}),
    );
    assert_eq!(err["isError"], true);
    assert_eq!(err["structuredContent"]["code"], "request_mismatch");
    let page = rpc(10, "tools/call", json!({"name":"discover","arguments":{}}));
    let page = &page["structuredContent"];
    assert_eq!(page["keys"][0]["key"], "plan");
    assert_eq!(*page, cli(path, "discover", &Value::Null)["ok"]);
    let next = command(path, "discover")
        .args(["--prefix", "pl", "--after", "plan", "--limit", "1"])
        .output()
        .unwrap();
    assert!(next.status.success());
    let next: Value = serde_json::from_slice(&next.stdout).unwrap();
    assert_eq!(next["ok"]["keys"], json!([]));
    let record = rpc(
        11,
        "tools/call",
        json!({"name":"get","arguments":{"id":first["ok"]["id"]}}),
    );
    assert_eq!(
        record["structuredContent"],
        cli(path, "get", &first["ok"]["id"])["ok"]
    );
    let item = &record["structuredContent"]["record"];
    assert_eq!(item["kind"], "observation");
    assert_eq!(item["report"]["text"], "Due Friday");
    assert!(item["recorded_at"].is_number());
    assert_eq!(
        *item,
        json!({
            "kind": "observation", "id": first["ok"]["id"],
            "recorded_at": item["recorded_at"],
            "report": {"origin":"msg1", "reported_by":"dispatch", "text":"Due Friday","occurred_at":null},
            "corrects": [], "corrected_by": []
        })
    );
    let err = rpc(
        12,
        "tools/call",
        json!({"name":"explain","arguments":{"id":item["id"]}}),
    );
    assert_eq!(err["isError"], true);
    assert!(
        err["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("get")
    );
    let recall = rpc(
        13,
        "tools/call",
        json!({"name":"recall","arguments":{"query":"When do we ship?","mode":"lexical","limit":1}}),
    );
    let page = &recall["structuredContent"];
    assert_eq!(page["mode"], "lexical");
    assert_eq!(page["hits"][0]["matched_id"], *new);
    assert_eq!(page["hits"][0]["versions"][0]["needs_review"], false);
    assert_eq!(*page, cli(path, "recall", &json!("When do we ship?"))["ok"]);
    let bounded = command(path, "recall")
        .args(["Friday", "--limit", "1", "--mode", "lexical"])
        .output()
        .unwrap();
    assert!(bounded.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&bounded.stdout).unwrap()["ok"]["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let err = rpc(
        14,
        "tools/call",
        json!({"name":"recall","arguments":{"query":"Friday","limit":0}}),
    );
    assert_eq!(err["structuredContent"]["code"], "invalid_input");
    let missing = cli(path, "get", &json!("absent"));
    let foreign = Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .arg("--store")
        .arg(path)
        .args(["--idle-seconds", "1"])
        .args(["--namespace", "other", "get", old.as_str().unwrap()])
        .output()
        .unwrap();
    assert!(!foreign.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&foreign.stdout).unwrap(),
        missing
    );
    assert_eq!(missing["error"]["code"], "invalid_input");
    drop(rpc);
    wait_for_idle_shutdown(path);
}

#[test]
fn score_requires_a_semantic_owner_and_validates_input_before_inference() {
    let dir = private();
    let store = dir.path().join("store");
    let path = store.as_path();
    let _owner = owner(path);
    let mut rpc = mcp(path);
    let mut score = |query: &str, ids: Vec<&str>| {
        let result = rpc(
            3,
            "tools/call",
            json!({"name":"score","arguments":{"query":query,"ids":ids}}),
        );
        assert_eq!(result["isError"], true);
        result["structuredContent"].clone()
    };
    let error = score("deadline", vec!["a"; 256]);
    assert_eq!(error["code"], "embedding_error");
    let out = command(path, "score")
        .args(["deadline", "a", "b"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"],
        error
    );
    for ids in [
        vec![],
        vec!["a"; 257],
        vec![" "],
        vec!["a\0b"],
        vec![&"x".repeat(129)],
    ] {
        assert_eq!(score("deadline", ids)["code"], "invalid_input");
    }
    for query in [" ", "a\0b", &"x".repeat(4097)] {
        assert_eq!(score(query, vec!["a"])["code"], "invalid_input");
    }
}

#[test]
fn lookup_distinguishes_queries_keys_and_sources() {
    let dir = private();
    let path = &dir.path().join("store");
    let _owner = owner(path);
    let mut rpc = mcp(path);
    let question = "When do we ship?";
    let error = rpc(
        2,
        "tools/call",
        json!({"name":"resolve","arguments":{"key":question}}),
    );
    assert_eq!(error["isError"], true);
    let detail = &error["structuredContent"];
    assert_eq!(detail["code"], "invalid_input");
    assert!(detail["message"].as_str().unwrap().contains("recall"));
    assert!(!detail.to_string().contains(question));
    assert_eq!(cli(path, "resolve", &json!(question))["error"], *detail);
    assert_eq!(
        cli(path, "resolve", &json!("missing"))["ok"]["versions"],
        json!([])
    );

    let source = cli(path, "observe", &report());
    let mut body = claim(&source["ok"]["id"]);
    body["key"] = json!(question);
    assert_eq!(cli(path, "derive", &body)["error"], *detail);
    body["key"] = json!(" Plan ");
    let created = cli(path, "derive", &body);
    assert!(created["ok"]["id"].is_string());
    assert_eq!(
        cli(path, "resolve", &json!("PLAN"))["ok"]["versions"][0]["id"],
        created["ok"]["id"]
    );
    let update = json!({"request_id":"r3","claim":body["claim"],"key":question,"expected":[created["ok"]["id"]]});
    assert_eq!(cli(path, "revise", &update)["error"], *detail);

    let page = rpc(
        3,
        "tools/call",
        json!({"name":"recall","arguments":{"query":"Friday"}}),
    );
    let hits = page["structuredContent"]["hits"].as_array().unwrap();
    let hit = hits.iter().find(|h| h["kind"] == "observation").unwrap();
    assert_eq!(hit["id"], source["ok"]["id"]);
    assert_eq!(hit["reason"]["kind"], "term_match");
    assert_eq!(hit["origin"], "msg1");
    assert_eq!(hit["reported_by"], "dispatch");
    let derived = hits.iter().find(|h| h["kind"] == "claim").unwrap();
    assert_eq!(derived["key"], "plan");
    assert!(derived.get("origin").is_none());
}

#[test]
fn competing_clients_share_one_auto_started_owner() {
    let dir = private();
    let path = dir.path().join("store");
    let race = |op: &str, left: Value, right: Value| {
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let task = scope.spawn(|| {
                start.wait();
                cli(&path, op, &left)
            });
            start.wait();
            let b = cli(&path, op, &right);
            (task.join().unwrap(), b)
        })
    };
    let (a, b) = race("observe", report(), report());
    assert_eq!(a, b);
    let source = &a["ok"]["id"];
    assert!(source.is_string());
    let left = claim(source);
    let mut right = claim(source);
    right["request_id"] = json!("r3");
    right["claim"]["text"] = json!("Different");
    let (a, b) = race("derive", left.clone(), right.clone());
    let (success, conflict, winner, loser) = if a.get("ok").is_some() {
        (a, b, left, right)
    } else {
        (b, a, right, left)
    };
    assert!(success["ok"]["id"].is_string());
    assert_eq!(conflict["error"]["code"], "conflict");
    assert_eq!(conflict["error"]["actual"], json!([success["ok"]["id"]]));
    wait_for_idle_shutdown(&path);
    let _reopened = owner(&path);
    let resolved = cli(&path, "resolve", &json!("plan"));
    let versions = resolved["ok"]["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    let id = &success["ok"]["id"];
    assert_eq!(versions[0]["id"], *id);
    assert_eq!(versions[0]["claim"], winner["claim"]);
    assert_eq!(cli(&path, "derive", &winner), success);
    assert_eq!(cli(&path, "derive", &loser), conflict);
    // The failed attempt left no receipt. Its request ID remains available.
    let mut fresh = loser;
    fresh["key"] = json!("alternative");
    assert!(cli(&path, "derive", &fresh)["ok"]["id"].is_string());
    assert_eq!(cli(&path, "resolve", &json!("plan")), resolved);
    assert_eq!(cli(&path, "history", id)["ok"]["versions"], json!([id]));
}

#[test]
fn refuses_a_shared_store_directory() {
    let dir = private();
    access::set_shared(dir.path(), true);
    let result = command(dir.path(), "init").output().unwrap();
    assert!(!result.status.success());
    assert!(!dir.path().join("memory.db").exists());
    // Refusal must not silently rewrite the existing permissions.
    assert!(palimpsest::platform::private_dir(dir.path()).is_err());
}

#[cfg(windows)]
#[test]
fn owner_identity_uses_the_local_directory_independently_of_path_case() {
    use palimpsest::platform::{local_path, pipe_name};
    for path in [
        r"\\server\share\demo",
        r"\\?\UNC\server\share\demo",
        r"\\.\pipe\demo",
    ] {
        assert!(local_path(Path::new(path)).is_err());
    }
    let dir = private();
    let path = dir.path().join("store");
    let alias = dir.path().join("STORE");
    let _owner = owner(&path);
    assert_eq!(pipe_name(&path).unwrap(), pipe_name(&alias).unwrap());
    let first = cli(&path, "observe", &report());
    assert!(first["ok"]["id"].is_string());
    assert_eq!(cli(&alias, "observe", &report()), first);
}

#[cfg(windows)]
#[test]
fn the_live_lock_cannot_be_replaced_and_a_stopped_lock_cannot_be_aliased() {
    let dir = private();
    let path = dir.path();
    let lock = path.join("owner.lock");
    let alias = path.join("alias");
    let first = owner(path);
    assert!(std::fs::rename(&lock, &alias).is_err());
    assert!(!command(path, "init").output().unwrap().status.success());
    assert!(cli(path, "observe", &report())["ok"]["id"].is_string());
    drop(first);
    std::fs::hard_link(&lock, &alias).unwrap();
    assert!(!command(path, "init").output().unwrap().status.success());
    std::fs::remove_file(alias).unwrap();
    assert!(command(path, "init").output().unwrap().status.success());
}

#[cfg(windows)]
#[test]
fn a_private_directory_cannot_hide_shared_files() {
    let dir = private();
    let path = dir.path();
    let init = || command(path, "init").output().unwrap().status.success();
    assert!(init());
    for name in ["memory.db", "owner.lock"] {
        let file = path.join(name);
        access::set_shared(&file, true);
        assert!(!init(), "accepted shared {name}");
        access::set_shared(&file, false);
        assert!(init());
    }
}

#[test]
fn refuses_a_redirected_store_directory() {
    let dir = private();
    let target = dir.path().join("target");
    let alias = dir.path().join("alias");
    palimpsest::platform::private_dir(&target).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    // A junction is a directory reparse point that needs no symlink privilege.
    #[cfg(windows)]
    {
        let out = Command::new("cmd.exe")
            .current_dir(dir.path())
            .args(["/d", "/c", "mklink", "/J", "alias", "target"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assert!(alias.is_dir());
    let result = command(&alias, "init").output().unwrap();
    assert!(!result.status.success());
    assert!(target.read_dir().unwrap().next().is_none());
}

#[test]
fn review_matches_cli_and_survives_restart() {
    let dir = private();
    let path = &dir.path().join("store");
    let first = owner(path);
    let source = cli(path, "observe", &report());
    let created = cli(path, "derive", &claim(&source["ok"]["id"]));
    let change = json!({"request_id":"r3","correction":source["ok"]["id"],"report":{"origin":"msg2","reported_by":"dispatch","text":"Due Monday"}});
    let corrected = cli(path, "observe", &change);
    let before = cli(path, "get", &created["ok"]["id"]);
    let invalid = command(path, "review")
        .args(["--before", "NaN"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let expected = cli(path, "review", &Value::Null);
    let candidate = &expected["ok"]["candidates"][0];
    assert_eq!(candidate["id"], created["ok"]["id"]);
    assert_eq!(
        candidate["reasons"],
        json!([{"code":"corrected_premise","path":[created["ok"]["id"],source["ok"]["id"],corrected["ok"]["id"]]}])
    );
    drop(first);
    let _second = owner(path);
    let mut rpc = mcp(path);
    let invoke = |args: Value| json!({"name":"review","arguments":args});
    let page = rpc(2, "tools/call", invoke(json!({})));
    assert_eq!(page["structuredContent"], expected["ok"]);
    let bad = rpc(3, "tools/call", invoke(json!({"limit":51})));
    assert_eq!(bad["structuredContent"]["code"], "invalid_input");
    let aged = rpc(4, "tools/call", invoke(json!({"before":4_000_000_000u64})));
    assert_eq!(
        aged["structuredContent"]["candidates"][0]["reasons"][1]["code"],
        "age"
    );
    assert_eq!(cli(path, "get", &created["ok"]["id"]), before);
}

#[test]
fn explicit_observation_links_are_atomic_and_replayable() {
    let dir = private();
    let path = &dir.path().join("store");
    let _owner = owner(path);
    let mut rpc = mcp(path);
    let source = cli(path, "observe", &report());
    let a = &source["ok"]["id"];
    let derived = cli(path, "derive", &claim(a));
    let b = &derived["ok"]["id"];
    let mut args = json!({"request_id":"r3","contradicts":b,"related_to":b,
        "report":{"origin":"msg2","reported_by":"planner","text":"Deadline disputed"}});
    assert_eq!(
        cli(path, "observe", &args)["error"]["code"],
        "invalid_input"
    );
    let mut foreign = Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .arg("--store")
        .arg(path)
        .args(["--namespace", "other", "observe"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(foreign.stdin.take().unwrap(), &report()).unwrap();
    let out = foreign.wait_with_output().unwrap();
    assert!(out.status.success());
    args["related_to"] = serde_json::from_slice::<Value>(&out.stdout).unwrap()["ok"]["id"].clone();
    assert!(args["related_to"].is_string());
    assert_eq!(
        cli(path, "observe", &args)["error"]["code"],
        "invalid_input"
    );
    assert_eq!(
        cli(path, "review", &Value::Null)["ok"]["candidates"],
        json!([])
    );
    assert_eq!(
        cli(path, "recall", &json!("disputed"))["ok"]["hits"],
        json!([])
    );
    args["related_to"] = a.clone();
    let wrote = rpc(2, "tools/call", json!({"name":"observe","arguments":args}));
    let c = &wrote["structuredContent"]["id"];
    assert!(c.is_string(), "{wrote}");
    assert_eq!(cli(path, "observe", &args)["ok"]["id"], *c);
    args["contradicts"] = Value::Null;
    assert_eq!(
        cli(path, "observe", &args)["error"]["code"],
        "request_mismatch"
    );
    let page = rpc(3, "tools/call", json!({"name":"review","arguments":{}}));
    let items = page["structuredContent"]["candidates"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let reasons = |id: &Value| &items.iter().find(|item| item["id"] == *id).unwrap()["reasons"];
    assert_eq!(reasons(b), &json!([{"code":"disputed_claim","path":[b,c]}]));
    assert_eq!(reasons(c), &json!([{"code":"contradiction","other_id":b}]));
    let resolved = cli(path, "resolve", &json!("plan"));
    let version = &resolved["ok"]["versions"][0];
    assert_eq!(version["needs_review"], true);
    assert_eq!(
        version["reasons"],
        json!([{"change":"contradiction","path":[b,c]}])
    );
    let explanation = rpc(
        4,
        "tools/call",
        json!({"name":"explain","arguments":{"id":b}}),
    );
    assert_eq!(explanation["structuredContent"]["explanation"], *version);
    let hits = cli(path, "recall", &json!("Ship"));
    assert_eq!(hits["ok"]["hits"][0]["versions"][0]["needs_review"], true);
    let get = |id| cli(path, "get", id)["ok"]["record"].clone();
    assert_eq!(get(a)["related_from"], json!([c]));
    assert_eq!(get(c)["related_to"], json!([a]));
    assert_eq!(get(b)["contradicts"], json!([c]));
    assert_eq!(get(c)["contradicts"], json!([b]));
    assert_eq!(get(b)["current"], true);
}

#[test]
fn timeline_matches_cli_and_mcp() {
    let dir = private();
    let store = dir.path().join("store");
    let path = store.as_path();
    let _owner = owner(path);
    let first = cli(path, "observe", &report())["ok"]["id"].clone();
    let correction = json!({
        "request_id":"later", "correction":first,
        "report":{"text":"Due Monday","origin":"msg2","reported_by":"dispatch"}
    });
    let fix = cli(path, "observe", &correction)["ok"]["id"].clone();
    let mut rpc = mcp(path);
    let first_page = rpc(
        2,
        "tools/call",
        json!({"name":"timeline","arguments":{"query":"Due","limit":1}}),
    );
    assert_eq!(first_page["structuredContent"]["next_after"], fix);
    let next = rpc(
        3,
        "tools/call",
        json!({"name":"timeline","arguments":{"query":"Due","limit":1,"after":fix}}),
    );
    let output = command(path, "timeline")
        .args(["Due", "--limit", "1", "--after", fix.as_str().unwrap()])
        .output()
        .unwrap();
    let result = serde_json::from_slice::<Value>(&output.stdout).unwrap();
    assert_eq!(next["structuredContent"], result["ok"]);
    assert_eq!(result["ok"]["hits"][0]["id"], first);
    assert_eq!(
        result["ok"]["hits"][0]["context"]["items"][0]["excerpt"],
        "Due Monday"
    );
    assert_eq!(result["ok"]["next_after"], Value::Null);
    let bad = command(path, "timeline")
        .args(["--before", "NaN"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}
