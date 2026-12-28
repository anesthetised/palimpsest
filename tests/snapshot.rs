mod fixture;

use fixture::private;
use palimpsest::embedding::{DIM, Embedder, Hashed, Role, Space};
use palimpsest::{Assessment, Basis, Claim, Confidence, Error, Observation, Store, Write};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

fn report(text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: format!("dispatch/{text}"),
        reported_by: "station".into(),
        occurred_at: Some(1_700_000_000),
    }
}

fn claim(text: &str, premise: &str) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        premises: vec![premise.into()],
        assessment: Assessment::Assessed {
            confidence: Confidence::Tentative,
            basis: vec![Basis::Inference],
            rationale: "Unconfirmed schedule".into(),
        },
    }
}

fn plan(premise: &str) -> Write {
    Write::Derive {
        key: "plan".into(),
        claim: claim("Meet at the station", premise),
    }
}

struct Encoder;

impl Embedder for Encoder {
    fn space(&self) -> Space {
        Space {
            provider: "fixture",
            ..Hashed.space()
        }
    }

    fn encode(&mut self, role: Role, _: &str) -> Result<Vec<f32>, Error> {
        let mut v = vec![0.; DIM];
        // A nonnegative hashed passage cannot give the same score.
        v[0] = if role == Role::Passage { -1. } else { 1. };
        Ok(v)
    }
}

// Fail after one record reaches the staging database.
struct Interrupted(bool);

impl Embedder for Interrupted {
    fn space(&self) -> Space {
        Hashed.space()
    }

    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
        if self.0 {
            return Err(Error::Embedding("interrupted restore"));
        }
        self.0 = true;
        Hashed.encode(role, text)
    }
}

#[test]
fn restored_history_evidence_and_receipts_survive_reopening_in_a_new_vector_space() {
    let source = private();
    let work = private();
    let archive = work.path().join("snapshot");
    let dest = work.path().join("restored");

    let mut store = Store::open(source.path(), Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let first = west.observe(report("Friday"), None).unwrap();
    let old = west.write_once("request", plan(&first)).unwrap();
    let child = west.derive("reminder", claim("Buy tickets", &old)).unwrap();
    let fix = west.observe(report("Monday"), Some(&first)).unwrap();
    let dispute = west
        .observe_with_links(report("Station closed"), None, Some(&old), Some(&fix))
        .unwrap();
    let revise = || Write::Revise {
        key: "plan".into(),
        expected: vec![old.clone()],
        claim: claim("Check the Monday schedule", &fix),
    };
    let current = west.write_once("revision", revise()).unwrap();
    let mut east = store.namespace("east").unwrap();
    let other = east.observe(report("Tuesday"), None).unwrap();
    let separate = east.write_once("request", plan(&other)).unwrap();
    drop(store);

    let ids = [
        first.clone(),
        old.clone(),
        child.clone(),
        fix.clone(),
        dispute,
        current.clone(),
    ];
    let inspect = |store: &mut Store| {
        let east = store.namespace("east").unwrap();
        assert!(east.get(&first).is_err());
        let eastern = json!([east.get(&other).unwrap(), east.get(&separate).unwrap()]);
        let west = store.namespace("west").unwrap();
        assert!(west.get(&other).is_err());
        let partial = west.context(std::slice::from_ref(&child), 1500).unwrap();
        assert!(!partial.complete && partial.over_budget > 0);
        json!({
            "east": eastern,
            "records": ids.each_ref().map(|id| west.get(id).unwrap()),
            "current": west.resolve("plan").unwrap(),
            "history": west.history(&current).unwrap(),
            "proof": west.explain(&child).unwrap(),
            "review": west.review(None, None, 10).unwrap(),
            "impact": west.impact(&first).unwrap(),
            "context": partial,
            "timeline": west.timeline(None, None, None, 10).unwrap(),
            "phrase": west.timeline(Some("Monday"), None, None, 10).unwrap(),
        })
    };
    let before = inspect(&mut Store::open(source.path(), Hashed).unwrap());
    assert_eq!(Store::export_snapshot(source.path(), &archive).unwrap(), 8);
    assert!(matches!(
        Store::restore_snapshot(&archive, &dest, Interrupted(false)),
        Err(Error::Embedding("interrupted restore"))
    ));
    assert!(!dest.exists());
    assert_eq!(
        inspect(&mut Store::open(source.path(), Hashed).unwrap()),
        before
    );
    source.close().unwrap();
    assert_eq!(
        Store::restore_snapshot(&archive, &dest, Encoder).unwrap(),
        8
    );
    let mut store = Store::open(&dest, Encoder).unwrap();
    assert_eq!(inspect(&mut store), before);

    let mut west = store.namespace("west").unwrap();
    let scores = west.score("station", &ids).unwrap();
    assert!(scores.complete && scores.scores.len() == ids.len());
    assert!(scores.scores.iter().all(|s| s.similarity == -1.));
    assert_eq!(west.write_once("request", plan(&first)).unwrap(), old);
    assert_eq!(west.write_once("revision", revise()).unwrap(), current);
    assert!(matches!(
        west.write_once("request", plan(&child)),
        Err(Error::RequestMismatch)
    ));
    assert!(matches!(
        west.write_once("stale", revise()),
        Err(Error::Conflict { actual }) if actual == [current.as_str()]
    ));
    let mut east = store.namespace("east").unwrap();
    assert_eq!(east.write_once("request", plan(&other)).unwrap(), separate);
    drop(store);
    assert_eq!(
        Store::export_snapshot(&dest, &work.path().join("again")).unwrap(),
        8
    );
}

#[test]
#[ignore = "requires a trusted local v0.7.0 executable"]
fn previous_release_and_candidate_exchange_snapshots_without_opening_each_others_files() {
    let previous = std::env::var_os("PALIMPSEST_PREVIOUS").expect("path to v0.7.0");
    let version = Command::new(&previous).arg("--version").output().unwrap();
    assert_eq!(version.stdout, b"palimpsest 0.7.0\n");
    let work = private();
    let path = |name: &str| work.path().join(name);
    let run = |dir: &str, args: &[&str]| {
        let out = Command::new(&previous)
            .current_dir(work.path())
            .args(["--store", dir])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };

    // Let the previous binary create the physical layout from a logical fixture.
    let fixture = private();
    let mut store = Store::open(fixture.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let report_id = ns.observe(report("Friday"), None).unwrap();
    let id = ns.write_once("request", plan(&report_id)).unwrap();
    let fix = ns.observe(report("Monday"), Some(&report_id)).unwrap();
    ns.observe_with_links(report("Disputed"), None, Some(&id), None)
        .unwrap();
    let current = ns
        .revise(
            "plan",
            std::slice::from_ref(&id),
            claim("Meet Monday", &fix),
        )
        .unwrap();
    let proof = ns.explain(&id).unwrap();
    assert!(proof.needs_review);
    drop(store);
    Store::export_snapshot(fixture.path(), &path("original")).unwrap();
    run("old", &["restore", "original"]);
    run("old", &["export", "backup"]);

    let old = path("old");
    let bytes = || fs::read(old.join("memory.db")).unwrap();
    let before = bytes();
    assert!(matches!(
        Store::open(&old, Hashed),
        Err(Error::IncompatibleStore)
    ));
    assert!(matches!(
        Store::reindex(&old, Hashed),
        Err(Error::IncompatibleStore)
    ));
    assert!(matches!(
        Store::export_snapshot(&old, &path("rejected")),
        Err(Error::IncompatibleStore)
    ));
    assert!(!path("rejected").exists());
    let seed = private();
    assert!(matches!(
        Store::open_reusing_passages(seed.path(), Encoder, &old),
        Err(Error::IncompatibleStore)
    ));
    assert!(!seed.path().join("memory.db").exists());
    assert!(before == bytes());

    let new = path("new");
    Store::restore_snapshot(&path("backup"), &new, Hashed).unwrap();
    assert_eq!(Store::reindex(&new, Hashed).unwrap(), 5);
    let mut candidate = Store::open(&new, Hashed).unwrap();
    let mut ns = candidate.namespace("demo").unwrap();
    assert_eq!(ns.write_once("request", plan(&report_id)).unwrap(), id);
    assert_eq!(ns.resolve("plan").unwrap()[0].id, current);
    assert_eq!(ns.history(&current).unwrap(), [current, id.clone()]);
    assert_eq!(json!(ns.explain(&id).unwrap()), json!(proof));
    assert!(!ns.recall("Monday", 5, None).unwrap().hits.is_empty());
    drop(candidate);
    Store::export_snapshot(&new, &path("again")).unwrap();
    for snapshot in ["backup", "again"] {
        assert_eq!(
            fs::read(path(snapshot)).unwrap(),
            fs::read(path("original")).unwrap()
        );
    }
    let upgraded = fs::read(new.join("memory.db")).unwrap();
    let refused = Command::new(&previous)
        .arg("--store")
        .arg(&new)
        .arg("init")
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(3));
    assert!(upgraded == fs::read(new.join("memory.db")).unwrap());
}

#[cfg(unix)]
fn assert_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
}

#[cfg(windows)]
fn assert_private(path: &Path) {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
    let file = fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    palimpsest::platform::verify_owner(file.as_raw_handle()).unwrap();
}

#[test]
fn offline_cli_and_failed_attempts_preserve_existing_files() {
    let source = private();
    let work = private();
    let archive = work.path().join("snapshot");
    let dest = work.path().join("new store");
    let mut store = Store::open(source.path(), Hashed).unwrap();
    let id = store
        .namespace("demo")
        .unwrap()
        .observe(report("Friday"), None)
        .unwrap();
    assert!(matches!(
        Store::export_snapshot(source.path(), &archive),
        Err(Error::Busy)
    ));
    assert!(!archive.exists());
    drop(store);

    let run = |dir: &Path, action: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_palimpsest"))
            .arg("--store")
            .arg(dir)
            .arg(action)
            .arg(&archive)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"1\n");
        assert!(output.stderr.is_empty());
    };
    run(source.path(), "export");
    let bytes = fs::read(&archive).unwrap();
    assert_private(&archive);
    assert!(Store::export_snapshot(source.path(), &archive).is_err());
    assert_eq!(fs::read(&archive).unwrap(), bytes);
    run(&dest, "restore");
    assert_private(&dest);
    assert!(Store::restore_snapshot(&archive, &dest, Hashed).is_err());
    let mut restored = Store::open(&dest, Hashed).unwrap();
    assert!(restored.namespace("demo").unwrap().get(&id).is_ok());

    fs::write(&archive, &bytes[..bytes.len() / 2]).unwrap();
    let missing = work.path().join("missing");
    assert!(Store::restore_snapshot(&archive, &missing, Hashed).is_err());
    assert!(!missing.exists());
}

#[test]
fn restores_more_than_one_write_queue_of_observations() {
    let source = private();
    let work = private();
    let archive = work.path().join("archive");
    let dest = work.path().join("new");
    let mut store = Store::open(source.path(), Hashed).unwrap();
    let mut ns = store.namespace("sample").unwrap();
    let mut last = String::new();
    for i in 0..300 {
        last = ns.observe(report(&format!("row {i}")), None).unwrap();
    }
    drop(store);
    assert_eq!(
        Store::export_snapshot(source.path(), &archive).unwrap(),
        300
    );
    assert_eq!(
        Store::restore_snapshot(&archive, &dest, Hashed).unwrap(),
        300
    );
    let mut restored = Store::open(&dest, Hashed).unwrap();
    let mut ns = restored.namespace("sample").unwrap();
    assert!(ns.get(&last).is_ok());
    ns.observe(report("another"), Some(&last)).unwrap();
}

#[test]
fn competing_heads_and_a_chain_of_corrections_survive_together() {
    let source = private();
    let work = private();
    let archive = work.path().join("archive");
    let dest = work.path().join("new");
    let mut store = Store::open(source.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let original = ns.observe(report("Earlier"), None).unwrap();
    let correction = ns.observe(report("Later"), Some(&original)).unwrap();
    let latest = ns.observe(report("Latest"), Some(&correction)).unwrap();
    let first = ns.derive("plan", claim("A", &original)).unwrap();
    let other = ns.derive("alternative", claim("B", &latest)).unwrap();
    drop(store);
    // Model an imported conflict. The normal writer rejects competing first writes.
    {
        let path = source.path().join("memory.db");
        let db = yantrikdb::YantrikDB::new(path.to_str().unwrap(), DIM).unwrap();
        db.conn()
            .execute(
                "UPDATE memories SET fact_key='plan',
          metadata=json_set(metadata,'$.fact_key','plan') WHERE rid=?1",
                [&other],
            )
            .unwrap();
    }
    Store::export_snapshot(source.path(), &archive).unwrap();
    Store::restore_snapshot(&archive, &dest, Hashed).unwrap();
    let mut restored = Store::open(&dest, Hashed).unwrap();
    let mut ns = restored.namespace("demo").unwrap();
    let versions = ns.resolve("plan").unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().any(|v| v.id == first && v.needs_review));
    assert!(versions.iter().any(|v| v.id == other && !v.needs_review));
    assert!(matches!(
        ns.revise("plan", &[first], claim("C", &latest)),
        Err(Error::Conflict { .. })
    ));
    let context = ns.context(&[original], 8192).unwrap();
    assert!(context.complete);
    assert!(serde_json::to_string(&context).unwrap().contains(&latest));
}
