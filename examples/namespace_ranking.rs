//! Candidate scoring on synthetic stores only. See docs/namespace-ranking.md.
use palimpsest::{
    Observation, Store,
    embedding::{DIM, Hashed},
};
use std::fs::{DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::time::Instant;
use yantrikdb::YantrikDB;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn seed(dir: &Path, ns: &str, count: usize) -> Result<()> {
    let mut store = Store::open(dir, Hashed)?;
    let mut scope = store.namespace(ns)?;
    for i in 0..count {
        let term = match (ns, i % 8) {
            ("a", 0) | ("b", 1..=7) => "zephyr",
            ("a", 1..=2) | ("b", 0) => "quokka",
            _ => "filler",
        };
        scope.observe(
            Observation {
                text: format!("{term} entry {i}"),
                origin: format!("{ns}/{i}"),
                reported_by: "station".into(),
                occurred_at: None,
            },
            None,
        )?;
    }
    Ok(())
}

// The normal owner has stopped. Retain its exclusive lock until the DB closes.
struct Probe {
    db: YantrikDB,
    _lock: File,
}

fn offline(dir: &Path) -> Result<Probe> {
    let lock = File::open(dir.join("owner.lock"))?;
    lock.try_lock()?;
    let db = YantrikDB::new(dir.join("memory.db").to_str().unwrap(), DIM)?;
    Ok(Probe { db, _lock: lock })
}

fn bytes(db: &YantrikDB) -> Result<u64> {
    Ok(db.conn().query_row(
        "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
        [],
        |r| r.get(0),
    )?)
}

// Match Namespace::lexical at limit 5, also returning BM25 for comparison.
fn measure(db: &YantrikDB, index: &str, label: &str) -> Result<Vec<(String, String, f64)>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(&format!(
        "SELECT m.rid, snippet({index}, 0, char(31), '', '…', 24), rank
         FROM {index} JOIN memories m ON m.rowid = {index}.rowid
         WHERE {index} MATCH ?1 AND m.namespace = 'a'
           AND m.consolidation_status = 'active'
           AND NOT EXISTS (
             SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
               AND l.link_type = 'supersedes' AND l.status = 'active'
               AND l.selection_state = 'selected')
         ORDER BY rank, m.rid LIMIT 15"
    ))?;
    let mut run = || {
        stmt.query_map(["\"quokka\" OR \"zephyr\""], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()
    };
    let expected = run()?;
    assert_eq!(expected.len(), 15);
    let mut times = Vec::new();
    for _ in 0..200 {
        let start = Instant::now();
        let hits = run()?;
        times.push(start.elapsed());
        assert_eq!(hits, expected);
    }
    times.sort_unstable();
    println!("{label} warm p50 {:?}, p95 {:?}", times[99], times[189]);
    Ok(expected)
}

fn main() -> Result<()> {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let b = root.path().join("b");
    let shared = root.path().join("shared");
    let snapshot = root.path().join("snapshot");
    for dir in [&a, &b] {
        DirBuilder::new().mode(0o700).create(dir)?;
    }
    seed(&a, "a", 128)?;
    seed(&b, "b", 896)?;
    Store::export_snapshot(&a, &snapshot)?;
    Store::restore_snapshot(&snapshot, &shared, Hashed)?;
    seed(&shared, "b", 896)?;

    let a = offline(&a)?;
    let b = offline(&b)?;
    let shared = offline(&shared)?;
    println!("Separate stores {} bytes", bytes(&a.db)? + bytes(&b.db)?);
    println!("Shared store {} bytes", bytes(&shared.db)?);
    let control = measure(&a.db, "memories_fts", "separate")?;
    let global = measure(&shared.db, "memories_fts", "shared")?;
    assert_ne!(control[0].0, global[0].0);

    // One extra external-content index per namespace. Static fixture only.
    let start = Instant::now();
    for ns in ["a", "b"] {
        shared.db.conn().execute_batch(&format!(
            "BEGIN;
             CREATE VIRTUAL TABLE fts_{ns} USING fts5(text, content=memories, content_rowid=rowid);
             INSERT INTO fts_{ns}(rowid, text) SELECT rowid, text FROM memories WHERE namespace = '{ns}';
             COMMIT;"
        ))?;
    }
    println!("Local indexes built in {:?}", start.elapsed());
    println!("Shared with local indexes {} bytes", bytes(&shared.db)?);
    assert_eq!(control, measure(&shared.db, "fts_a", "local")?);
    Ok(())
}
