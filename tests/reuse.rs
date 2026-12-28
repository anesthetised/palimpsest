#[path = "fixture/access.rs"]
mod access;
#[cfg(feature = "e5")]
mod common;
mod fixture;

use fixture::private;
use palimpsest::embedding::{DIM, Embedder, Hashed, Role, Space};
use palimpsest::{Assessment, Claim, Error, Observation, Record, Store, Write};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use yantrikdb::YantrikDB;

#[derive(Clone, Default)]
struct Encoder {
    passages: Arc<AtomicUsize>,
    queries: Arc<AtomicUsize>,
}

impl Embedder for Encoder {
    fn space(&self) -> Space {
        Space {
            provider: "fixture",
            revision: "v1",
            preprocessing: "role",
            dimensions: DIM,
        }
    }

    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
        match role {
            Role::Query => self.queries.fetch_add(1, Ordering::SeqCst),
            Role::Passage => self.passages.fetch_add(1, Ordering::SeqCst),
        };
        let mut v = vec![0.; DIM];
        v[if role == Role::Query {
            0
        } else {
            1 + text.len() % (DIM - 1)
        }] = 1.;
        Ok(v)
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

fn claim(text: &str, premise: &str) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        premises: vec![premise.into()],
        assessment: Assessment::Unassessed,
    }
}

#[test]
fn rebuild_reuses_only_exact_observation_text_in_the_same_namespace() {
    let old = private();
    let new = private();
    let mut store = Store::open(old.path(), Hashed).unwrap();
    let mut ns = store.namespace("ab").unwrap();
    let prior = ns.observe(report("c"), None).unwrap();
    ns.observe(report("untouched"), None).unwrap();
    ns.derive("plan", claim("forecast", &prior)).unwrap();
    drop(store);
    assert_eq!(Store::reindex(old.path(), Encoder::default()).unwrap(), 3);

    let model = Encoder::default();
    let snapshot = fs::read(old.path().join("memory.db")).unwrap();
    let mut store = Store::open_reusing_passages(new.path(), model.clone(), old.path()).unwrap();
    assert_eq!(fs::read(old.path().join("memory.db")).unwrap(), snapshot);
    assert_eq!(fs::read_dir(old.path()).unwrap().count(), 2);
    // Source ownership and all SQLite handles must be released before startup returns.
    let original = Store::open(old.path(), Encoder::default()).unwrap();
    let vector = original.passage("ab", &prior).unwrap();
    drop(original);
    old.close().unwrap();

    let mut ns = store.namespace("ab").unwrap();
    assert!(ns.get(&prior).is_err());
    assert!(ns.resolve("plan").unwrap().is_empty());
    assert!(ns.timeline(None, None, None, 10).unwrap().hits.is_empty());
    let write = || Write::Observe {
        report: Observation {
            origin: "new-origin".into(),
            ..report("c")
        },
        correction: None,
        contradicts: None,
        related_to: None,
    };
    let id = ns.write_once("request", write()).unwrap();
    assert_ne!(id, prior);
    assert_eq!(ns.write_once("request", write()).unwrap(), id);
    assert!(
        matches!(ns.get(&id).unwrap(), Record::Observation {report, ..} if report.origin == "new-origin")
    );
    let other = ns.observe(report("c"), Some(&id)).unwrap();
    assert_ne!(id, other);
    assert!(
        matches!(ns.get(&other).unwrap(), Record::Observation {corrects, ..} if corrects == [id.clone()])
    );
    assert_eq!(model.passages.load(Ordering::SeqCst), 0);
    let scores = ns.score("c", std::slice::from_ref(&id)).unwrap();
    assert_eq!(scores.generation, 0);
    assert_eq!(scores.scores[0].similarity, 0.);
    assert_eq!(model.queries.load(Ordering::SeqCst), 1);
    ns.observe(report("c\n"), None).unwrap();
    ns.observe(report("forecast"), None).unwrap();
    ns.derive("plan", claim("c", &id)).unwrap();
    let mut other = store.namespace("a").unwrap();
    other.observe(report("bc"), None).unwrap();
    other.observe(report("c"), None).unwrap();
    assert_eq!(model.passages.load(Ordering::SeqCst), 5);
    assert_eq!(
        vector
            .similarity(&store.passage("ab", &id).unwrap())
            .unwrap(),
        1.
    );
    drop(store);

    // Reopening never resurrects the transient seed or an omitted observation.
    let mut reopened = Store::open(new.path(), model.clone()).unwrap();
    let mut ns = reopened.namespace("ab").unwrap();
    assert!(
        ns.recall("untouched", 5, Some(palimpsest::RecallMode::Lexical))
            .unwrap()
            .hits
            .is_empty()
    );
    ns.observe(report("c"), None).unwrap();
    assert_eq!(model.passages.load(Ordering::SeqCst), 6);
}

fn fixture(dir: &Path) {
    let mut store = Store::open(dir, Encoder::default()).unwrap();
    store
        .namespace("demo")
        .unwrap()
        .observe(report("ok"), None)
        .unwrap();
}

#[test]
fn incompatible_or_inactive_rows_fall_back_to_inference() {
    let old = private();
    let new = private();
    fixture(old.path());
    {
        let db = YantrikDB::new(old.path().join("memory.db").to_str().unwrap(), DIM).unwrap();
        db.conn().execute_batch(
            "INSERT INTO memories (rid, text, embedding, namespace, source, metadata, created_at, updated_at, last_access)
             SELECT value, value, embedding, namespace, source, metadata, 1, 1, 1
               FROM memories, json_each('[\"stale\",\"foreign\",\"damaged\",\"short\",\"hidden\",\"staged\"]');
             UPDATE memories SET embedding_generation = 1 WHERE rid = 'stale';
             UPDATE memories SET embedding_model = 'another' WHERE rid = 'foreign';
             UPDATE memories SET embedding = zeroblob(length(embedding)) WHERE rid = 'damaged';
             UPDATE memories SET embedding = zeroblob(4) WHERE rid = 'short';
             UPDATE memories SET consolidation_status = 'tombstoned' WHERE rid = 'hidden';
             UPDATE memories SET embedding_new = embedding WHERE rid = 'staged';",
        ).unwrap();
    }
    let model = Encoder::default();
    let mut rebuilt = Store::open_reusing_passages(new.path(), model.clone(), old.path()).unwrap();
    let mut ns = rebuilt.namespace("demo").unwrap();
    ns.observe(report("ok"), None).unwrap();
    assert_eq!(model.passages.load(Ordering::SeqCst), 0);
    for text in ["stale", "foreign", "damaged", "short", "hidden", "staged"] {
        ns.observe(report(text), None).unwrap();
    }
    assert_eq!(model.passages.load(Ordering::SeqCst), 6);
}

#[test]
fn source_and_destination_are_separate_exclusive_stores() {
    let old = private();
    let new = private();
    let rebuild = || Store::open_reusing_passages(new.path(), Encoder::default(), old.path());
    assert!(rebuild().is_err());
    assert_eq!(fs::read_dir(old.path()).unwrap().count(), 0);
    assert!(
        Store::open_reusing_passages(new.path(), Encoder::default(), &old.path().join("missing"))
            .is_err()
    );
    assert!(!old.path().join("missing").exists());
    let owner = Store::open(old.path(), Encoder::default()).unwrap();
    assert!(matches!(rebuild(), Err(Error::Busy)));
    drop(owner);
    assert!(matches!(
        Store::open_reusing_passages(old.path(), Encoder::default(), old.path()),
        Err(Error::Busy)
    ));
    let owner = Store::open(new.path(), Encoder::default()).unwrap();
    assert!(matches!(rebuild(), Err(Error::Busy)));
    drop(owner);
    assert!(matches!(rebuild(), Err(Error::Invalid(_))));
}

#[test]
fn reject_unsafe_sources_and_other_vector_spaces() {
    let old = private();
    let new = private();
    fixture(old.path());
    let rebuild = || Store::open_reusing_passages(new.path(), Encoder::default(), old.path());
    access::set_shared(old.path(), true);
    assert!(matches!(rebuild(), Err(Error::Invalid(_))));
    access::set_shared(old.path(), false);
    for suffix in ["-wal", "-journal"] {
        let path = old.path().join(format!("memory.db{suffix}"));
        fs::write(&path, "pending").unwrap();
        assert!(matches!(rebuild(), Err(Error::Invalid(_))));
        fs::remove_file(path).unwrap();
    }
    for name in ["memory.db", "owner.lock"] {
        let link = old.path().join("alias");
        fs::hard_link(old.path().join(name), &link).unwrap();
        assert!(matches!(rebuild(), Err(Error::Invalid(_))));
        fs::remove_file(link).unwrap();
    }
    #[cfg(unix)]
    {
        let target = old.path().join("memory.db");
        let file = old.path().join("hidden");
        fs::rename(&target, &file).unwrap();
        std::os::unix::fs::symlink(&file, &target).unwrap();
        assert!(matches!(rebuild(), Err(Error::Invalid(_))));
        fs::remove_file(&target).unwrap();
        fs::rename(file, target).unwrap();
    }
    assert!(matches!(
        Store::open_reusing_passages(new.path(), Hashed, old.path()),
        Err(Error::Embedding(_))
    ));
    let hashed = private();
    let target = private();
    drop(Store::open(hashed.path(), Hashed).unwrap());
    assert!(matches!(
        Store::open_reusing_passages(target.path(), Encoder::default(), hashed.path()),
        Err(Error::Embedding(_))
    ));
}

#[test]
fn the_seed_has_a_hard_row_limit() {
    let old = private();
    let new = private();
    fixture(old.path());
    {
        let db = YantrikDB::new(old.path().join("memory.db").to_str().unwrap(), DIM).unwrap();
        db.conn().execute_batch(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 8192)
             INSERT INTO memories (rid, text, embedding, namespace, source, metadata, created_at, updated_at, last_access)
             SELECT n, 'note ' || n, embedding, namespace, source, metadata, 1, 1, 1
               FROM memories, seq WHERE text = 'ok';",
        ).unwrap();
    }
    let model = Encoder::default();
    let mut rebuilt = Store::open_reusing_passages(new.path(), model.clone(), old.path()).unwrap();
    let mut ns = rebuilt.namespace("demo").unwrap();
    ns.observe(report("note 8191"), None).unwrap();
    assert_eq!(model.passages.load(Ordering::SeqCst), 0);
    ns.observe(report("note 8192"), None).unwrap();
    assert_eq!(model.passages.load(Ordering::SeqCst), 1);
}

#[cfg(feature = "e5")]
#[test]
fn cli_requires_an_explicit_e5_owner() {
    let target = private();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .arg("--store")
        .arg(target.path())
        .args([
            "serve",
            "--reuse-passages-from",
            "absent",
            "--idle-seconds",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--e5"));
    assert!(!target.path().join("memory.db").exists());
    let missing = target.path().join("missing");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .arg("--store")
        .arg(&missing)
        .args([
            "serve",
            "--e5",
            "model",
            "tokenizer",
            "runtime",
            "--reuse-passages-from",
        ])
        .arg(&missing)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!missing.exists());
}

#[cfg(feature = "e5")]
#[test]
#[ignore = "requires verified local E5 files and a trusted ONNX Runtime library"]
fn cli_releases_source_before_ready_and_rebuilds_an_e5_store() {
    use palimpsest::embedding::E5;
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    let [model, tokenizer, runtime] = ["E5_MODEL", "E5_TOKENIZER", "E5_RUNTIME"]
        .map(|name| PathBuf::from(std::env::var_os(name).unwrap()));
    let encoder = || E5::load(&model, &tokenizer, &runtime).unwrap();
    let old = private();
    let new = private();
    let mut original = Store::open(old.path(), encoder()).unwrap();
    let record = original
        .namespace("demo")
        .unwrap()
        .observe(report("Friday"), None)
        .unwrap();
    let before = original.passage("demo", &record).unwrap();
    drop(original);
    let mut owner = Command::new(env!("CARGO_BIN_EXE_palimpsest"))
        .arg("--store")
        .arg(new.path())
        .args(["serve", "--idle-seconds", "1", "--e5"])
        .args([&model, &tokenizer, &runtime])
        .arg("--reuse-passages-from")
        .arg(old.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(owner.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "ready\n");
    fs::File::open(old.path().join("owner.lock"))
        .unwrap()
        .try_lock()
        .unwrap();
    old.close().unwrap();
    let mut socket = common::connect(new.path());
    let request = serde_json::json!({"namespace":"demo","operation":{"op":"observe",
        "args":{"request_id":"replay","report":report("Friday")}}});
    writeln!(socket, "{request}").unwrap();
    line.clear();
    BufReader::new(socket).read_line(&mut line).unwrap();
    let response: serde_json::Value = serde_json::from_str(&line).unwrap();
    let id = response["ok"]["id"].as_str().unwrap();
    assert_ne!(id, record);
    assert!(owner.wait().unwrap().success());
    let rebuilt = Store::open(new.path(), encoder()).unwrap();
    assert!(
        before
            .similarity(&rebuilt.passage("demo", id).unwrap())
            .unwrap()
            > 0.99999
    );
}
