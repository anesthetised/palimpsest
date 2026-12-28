//! Counterexamples for ADR 0017. These describe the pinned backend when
//! bypassing the owner. Never require a future purge to behave this way.
use palimpsest::embedding::{DIM, Hashed};
use palimpsest::{Assessment, Claim, Error, Observation, Record, Store, Write};
use std::fs;
use std::process::Command;
use tempfile::TempDir;
use yantrikdb::YantrikDB;

fn claim(premise: &str, text: &str) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        premises: vec![premise.into()],
        assessment: Assessment::Unassessed,
    }
}

fn report() -> Write {
    Write::Observe {
        report: Observation {
            text: "Friday noon".into(),
            origin: "dispatch-1".into(),
            reported_by: "dispatch".into(),
            occurred_at: None,
        },
        correction: None,
        contradicts: None,
        related_to: None,
    }
}

fn private() -> TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

fn stopped_backend(dir: &TempDir) -> YantrikDB {
    let path = dir.path().join("memory.db");
    YantrikDB::new(path.to_str().unwrap(), DIM).unwrap()
}

fn forget(db: &YantrikDB, id: &str) {
    assert!(db.forget(id).unwrap());
    let cleared: bool = db
        .conn()
        .query_row(
            "SELECT consolidation_status = 'tombstoned' AND erased_at IS NOT NULL
                    AND text = '' AND metadata = '{}' AND embedding IS NULL
             FROM memories WHERE rid = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(cleared);
}

#[test]
fn backend_forget_leaves_derived_text_visible_and_loses_the_observation_receipt() {
    let dir = private();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let o = ns.write_once("report", report()).unwrap();
    let c = ns.derive("plan", claim(&o, "Meet Friday noon")).unwrap();
    let d = ns
        .derive("reminder", claim(&c, "Reminder Friday noon"))
        .unwrap();
    assert_eq!(ns.explain(&d).unwrap().origins, ["dispatch-1"]);
    drop(store);

    {
        let db = stopped_backend(&dir);
        forget(&db, &o);
        // A link op targets the claim, even when its payload names the report.
        let retained: bool = db
            .conn()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM record_links l JOIN oplog op ON op.op_id = l.link_id
                 WHERE l.source_rid = ?1 AND l.target_rid = ?2 AND l.status = 'broken_target_forgotten'
                   AND op.op_type = 'link' AND op.target_rid = ?1
                   AND json_extract(op.payload, '$.target_rid') = ?2)",
                [&c, &o],
                |row| row.get(0),
            )
            .unwrap();
        assert!(retained);
    }
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    assert!(store.passage("demo", &o).is_err());
    assert!(store.passage("demo", &d).is_ok());
    let mut ns = store.namespace("demo").unwrap();
    assert!(matches!(ns.get(&o), Err(Error::Invalid(_))));
    assert!(ns.explain(&c).unwrap().claim.premises.is_empty());
    for (key, id) in [("plan", &c), ("reminder", &d)] {
        let heads = ns.resolve(key).unwrap();
        assert_eq!(heads.len(), 1);
        assert_eq!(&heads[0].id, id);
        assert!(heads[0].claim.text.contains("Friday noon"));
        assert!(heads[0].origins.is_empty() && !heads[0].needs_review);
    }
    let retry = ns.write_once("report", report()).unwrap();
    assert_ne!(retry, o);
    assert!(
        matches!(ns.get(&retry), Ok(Record::Observation { report, .. }) if report.text == "Friday noon")
    );
}

#[test]
fn both_backend_tombstones_promote_the_previous_head() {
    check_head(true);
    check_head(false);
}

fn check_head(keep_text: bool) {
    let dir = private();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let o = ns.write_once("report", report()).unwrap();
    let c1 = ns.derive("plan", claim(&o, "Meet Friday")).unwrap();
    let revise = || Write::Revise {
        key: "plan".into(),
        expected: vec![c1.clone()],
        claim: claim(&o, "Meet Friday noon"),
    };
    let c2 = ns.write_once("revise", revise()).unwrap();
    let d = ns
        .derive("reminder", claim(&c2, "Reminder Friday noon"))
        .unwrap();
    assert_eq!(ns.resolve("plan").unwrap()[0].id, c2);
    assert_eq!(ns.explain(&d).unwrap().claim.premises, [c2.as_str()]);
    drop(store);

    let db = stopped_backend(&dir);
    if keep_text {
        assert!(db.forget_keep_text(&c2, None).unwrap());
    } else {
        forget(&db, &c2);
    }
    drop(db);
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    assert!(matches!(ns.get(&c2), Err(Error::Invalid(_))));
    let heads = ns.resolve("plan").unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].id, c1);
    assert!(!heads[0].needs_review);
    let dependent = &ns.resolve("reminder").unwrap()[0];
    assert_eq!(dependent.id, d);
    assert_eq!(dependent.claim.text, "Reminder Friday noon");
    assert!(dependent.claim.premises.is_empty() && !dependent.needs_review);
    let retry = ns.write_once("revise", revise()).unwrap();
    if keep_text {
        // The receipt still discloses an ID that get cannot return.
        assert_eq!(retry, c2);
        return;
    }
    assert_ne!(retry, c2);
    let current = &ns.resolve("plan").unwrap()[0];
    assert_eq!(current.id, retry);
    assert_eq!(current.claim.text, "Meet Friday noon");
}

#[test]
fn backend_forget_blocks_new_exports_and_reindex_but_old_snapshots_restore() {
    let dir = private();
    let work = private();
    let before = work.path().join("before");
    let after = work.path().join("after");
    let dest = work.path().join("restored");
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let o = store
        .namespace("demo")
        .unwrap()
        .write_once("report", report())
        .unwrap();
    drop(store);
    assert_eq!(Store::export_snapshot(dir.path(), &before).unwrap(), 1);
    forget(&stopped_backend(&dir), &o);
    assert!(matches!(
        Store::export_snapshot(dir.path(), &after),
        Err(Error::Invalid("invalid or unsupported snapshot"))
    ));
    assert!(!after.exists());
    assert!(matches!(
        Store::reindex(dir.path(), Hashed),
        Err(Error::Embedding("unsupported storage layout for reindex"))
    ));
    let mut reopened = Store::open(dir.path(), Hashed).unwrap();
    assert!(reopened.namespace("demo").unwrap().get(&o).is_err());
    drop(reopened);

    assert_eq!(Store::restore_snapshot(&before, &dest, Hashed).unwrap(), 1);
    let mut restored = Store::open(&dest, Hashed).unwrap();
    let mut ns = restored.namespace("demo").unwrap();
    assert!(
        matches!(ns.get(&o), Ok(Record::Observation { report, .. }) if report.text == "Friday noon")
    );
    assert_eq!(ns.write_once("report", report()).unwrap(), o);
}

#[test]
fn a_committed_forget_survives_a_crash_with_plaintext_still_on_disk() {
    const CHILD: &str = "PALIMPSEST_ERASURE_CHILD";
    if let Some(parent) = std::env::var_os(CHILD) {
        // Even a manually set environment variable can only select a parent.
        let dir = tempfile::tempdir_in(parent).unwrap();
        let mut store = Store::open(dir.path(), Hashed).unwrap();
        let mut ns = store.namespace("demo").unwrap();
        let id = ns.write_once("report", report()).unwrap();
        ns.observe(
            Observation {
                text: "Other shipment".into(),
                origin: "dispatch-2".into(),
                reported_by: "dispatch".into(),
                occurred_at: None,
            },
            None,
        )
        .unwrap();
        drop(store);

        let db = stopped_backend(&dir);
        db.conn().busy_timeout(std::time::Duration::ZERO).unwrap();
        // Pin a snapshot before the commit so TRUNCATE cannot finish.
        let reader = YantrikDB::new(":memory:", DIM).unwrap();
        let conn = reader.conn();
        conn.execute(
            "ATTACH DATABASE ?1 AS fixture",
            [dir.path().join("memory.db").to_str().unwrap()],
        )
        .unwrap();
        conn.execute_batch("BEGIN").unwrap();
        let old_text = || {
            conn.query_row(
                "SELECT text FROM fixture.memories WHERE rid = ?1",
                [&id],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        assert_eq!(old_text(), "Friday noon");
        forget(&db, &id);
        assert!(db.stats(None).unwrap().erase_wal_pending);
        assert_eq!(old_text(), "Friday noon");
        // Lose the process before either connection can close cleanly.
        std::process::exit(42);
    }
    let parent = private();
    let status = Command::new(std::env::current_exe().unwrap())
        .env(CHILD, parent.path())
        .args([
            "--exact",
            "a_committed_forget_survives_a_crash_with_plaintext_still_on_disk",
        ])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    let dir = fs::read_dir(parent.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(dir.join("memory.db-wal").metadata().unwrap().len() > 0);
    let file = fs::read(dir.join("memory.db")).unwrap();
    let marker = b"Friday noon";
    assert!(file.windows(marker.len()).any(|w| w == marker));

    let mut store = Store::open(&dir, Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    assert!(ns.recall("Friday", 5, None).unwrap().hits.is_empty());
    assert_eq!(ns.recall("shipment", 5, None).unwrap().hits.len(), 1);
    assert_eq!(ns.timeline(None, None, None, 5).unwrap().hits.len(), 1);
}

// Model the inspection step only. These fixtures have one stopped, private
// database, no sidecars, and no competing writers. Never print the binding.
#[derive(PartialEq)]
struct Scope {
    directory: std::path::PathBuf,
    target: String,
    database: blake3::Hash,
}

#[derive(Debug, PartialEq)]
struct Counts {
    records: usize,
    receipts: usize,
    vectors: usize,
    links: usize,
}

fn inspect(dir: &TempDir, target: &str) -> (Counts, Scope) {
    for suffix in ["-wal", "-journal", "-shm"] {
        assert!(
            !dir.path()
                .join(format!("memory.db{suffix}"))
                .try_exists()
                .unwrap()
        );
    }
    let file = dir.path().join("memory.db");
    let scope = Scope {
        directory: dir.path().to_owned(),
        target: target.into(),
        database: blake3::hash(&fs::read(&file).unwrap()),
    };
    let reader = YantrikDB::new(":memory:", DIM).unwrap();
    let conn = reader.conn();
    conn.execute("ATTACH DATABASE ?1 AS fixture", [file.to_str().unwrap()])
        .unwrap();
    // Count the connected component for review, including historical versions.
    // Association alone never authorizes removal of a neighbor.
    let counts = conn
        .query_row(
            "WITH RECURSIVE affected(id) AS (
               SELECT rid FROM fixture.memories WHERE namespace = 'demo' AND rid = ?1
               UNION
               SELECT target_rid FROM fixture.record_links JOIN affected ON source_rid = id
               UNION
               SELECT source_rid FROM fixture.record_links JOIN affected ON target_rid = id
             )
             SELECT count(*), count(json_extract(metadata, '$.palimpsest_request')),
                    count(embedding),
                    (SELECT count(*) FROM fixture.record_links WHERE source_rid IN affected)
               FROM fixture.memories WHERE rid IN affected AND namespace = 'demo'
             HAVING count(*) > 0 AND count(*) = (SELECT count(*) FROM affected)",
            [target],
            |r| {
                Ok(Counts {
                    records: r.get(0)?,
                    receipts: r.get(1)?,
                    vectors: r.get(2)?,
                    links: r.get(3)?,
                })
            },
        )
        .unwrap();
    (counts, scope)
}

#[test]
fn matching_counts_cannot_confirm_a_different_or_stale_plan() {
    let dir = private();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let o = ns.write_once("report", report()).unwrap();
    let c = ns.derive("plan", claim(&o, "Meet Friday noon")).unwrap();
    ns.derive("reminder", claim(&c, "Reminder Friday noon"))
        .unwrap();
    store
        .namespace("other")
        .unwrap()
        .write_once("report", report())
        .unwrap();
    drop(store);

    let (counts, approved) = inspect(&dir, &o);
    assert_eq!(
        counts,
        Counts {
            records: 3,
            receipts: 1,
            vectors: 3,
            links: 2
        }
    );
    assert!(approved == inspect(&dir, &o).1);
    let (same, wrong_target) = inspect(&dir, &c);
    assert_eq!(same, counts);
    assert!(wrong_target != approved);

    // Reindex changes the generation without changing the graph or counts.
    assert_eq!(Store::reindex(dir.path(), Hashed).unwrap(), 4);
    let (same, rebuilt) = inspect(&dir, &o);
    assert_eq!(same, counts);
    assert!(rebuilt != approved);
}
