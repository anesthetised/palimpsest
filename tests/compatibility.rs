mod fixture;

use fixture::private;
use palimpsest::embedding::{Embedder, Hashed};
use palimpsest::{Error, Observation, Store};
use std::fs;
use std::path::Path;
use yantrikdb::YantrikDB;

fn populated(dir: &Path) -> String {
    let mut store = Store::open(dir, Hashed).unwrap();
    store
        .namespace("demo")
        .unwrap()
        .observe(
            Observation {
                text: "Friday".into(),
                origin: "message".into(),
                reported_by: "dispatch".into(),
                occurred_at: None,
            },
            None,
        )
        .unwrap()
}

// Build the fixture with plain SQLite. Reopening it through the backend
// would itself run migrations and could invalidate the test.
fn edit(dir: &Path, sql: &str) -> YantrikDB {
    let db = YantrikDB::new(":memory:", 1).unwrap();
    db.conn()
        .execute(
            "ATTACH DATABASE ? AS fixture",
            [dir.join("memory.db").to_str().unwrap()],
        )
        .unwrap();
    db.conn().execute_batch(sql).unwrap();
    db
}

fn assert_refused(dir: &Path) {
    let bytes = || fs::read(dir.join("memory.db")).unwrap();
    let before = bytes();
    assert!(matches!(
        Store::open(dir, Hashed),
        Err(Error::IncompatibleStore)
    ));
    assert!(before == bytes());
    assert!(matches!(
        Store::reindex(dir, Hashed),
        Err(Error::IncompatibleStore)
    ));
    assert!(before == bytes());
}

#[test]
fn only_absence_allows_initialization() {
    for name in ["memory.db-wal", "memory.db-shm", "memory.db-journal"] {
        let dir = private();
        let sidecar = dir.path().join(name);
        fs::write(&sidecar, "pending").unwrap();
        assert!(matches!(
            Store::open(dir.path(), Hashed),
            Err(Error::IncompatibleStore)
        ));
        assert!(!dir.path().join("memory.db").exists());
        assert_eq!(fs::read(sidecar).unwrap(), b"pending");
    }
    let dir = private();
    let file = dir.path().join("memory.db");
    fs::write(&file, []).unwrap();
    assert_refused(dir.path());
    fs::write(&file, b"not a database").unwrap();
    assert_refused(dir.path());
}

#[test]
fn rejects_hard_links_to_the_database_and_each_sidecar() {
    let dir = private();
    populated(dir.path());
    for name in [
        "memory.db",
        "memory.db-wal",
        "memory.db-shm",
        "memory.db-journal",
    ] {
        let path = dir.path().join(name);
        let link = dir.path().join("alias");
        if name != "memory.db" {
            fs::write(&path, []).unwrap();
        }
        fs::hard_link(&path, &link).unwrap();
        assert_refused(dir.path());
        fs::remove_file(link).unwrap();
        if name != "memory.db" {
            fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn a_foreign_database_is_never_initialized_even_with_lookalike_metadata() {
    let dir = private();
    drop(edit(
        dir.path(),
        "CREATE TABLE fixture.desk (note TEXT);
        INSERT INTO fixture.desk VALUES ('station');",
    ));
    assert_refused(dir.path());
    let db = edit(
        dir.path(),
        "CREATE TABLE fixture.meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO fixture.meta VALUES ('schema_version','58'),('active_generation','0');",
    );
    db.conn()
        .execute(
            "INSERT INTO fixture.meta VALUES ('palimpsest.vector_space', ?1)",
            [serde_json::to_string(&Hashed.space()).unwrap()],
        )
        .unwrap();
    drop(db);
    assert_refused(dir.path());
}

#[test]
fn reject_unknown_versions_and_changed_layout_before_writing_any_page() {
    let source = private();
    populated(source.path());
    for sql in [
        "UPDATE fixture.meta SET value = '59' WHERE key = 'schema_version'",
        "UPDATE fixture.meta SET value = '57' WHERE key = 'schema_version'",
        "UPDATE fixture.meta SET value = '56' WHERE key = 'schema_version'",
        "UPDATE fixture.meta SET value = '058' WHERE key = 'schema_version'",
        "INSERT INTO fixture.meta VALUES ('erase_backfill_467','pending')",
        "INSERT INTO fixture.meta VALUES ('erase_scrub_467','pending')",
        "DELETE FROM fixture.meta WHERE key = 'schema_version'",
        "DELETE FROM fixture.meta WHERE key = 'active_generation'",
        "UPDATE fixture.meta SET value = '01' WHERE key = 'active_generation'",
        "UPDATE fixture.memories SET source = 'other'",
        "UPDATE fixture.meta SET value = '{}' WHERE key = 'palimpsest.vector_space'",
        "INSERT INTO fixture.meta VALUES ('palimpsest.format_version','2')",
        "PRAGMA fixture.user_version = 1",
        "PRAGMA fixture.application_id = 42",
        "DROP TABLE fixture.memory_chunks",
        "ALTER TABLE fixture.memories ADD COLUMN future TEXT",
        "CREATE TABLE fixture.unknown (item TEXT)",
    ] {
        let dir = private();
        fs::copy(
            source.path().join("memory.db"),
            dir.path().join("memory.db"),
        )
        .unwrap();
        drop(edit(dir.path(), sql));
        assert_refused(dir.path());
        let target = private();
        let archive = target.path().join("archive");
        assert!(
            matches!(
                Store::export_snapshot(dir.path(), &archive),
                Err(Error::IncompatibleStore)
            ),
            "{sql}"
        );
        assert!(!archive.exists());
        assert!(!dir.path().join("memory.db-wal").exists());
        assert!(!dir.path().join("memory.db-shm").exists());
    }
}

#[test]
fn a_committed_version_in_the_wal_takes_precedence_over_the_main_file() {
    let dir = private();
    populated(dir.path());
    let path = dir.path().join("memory.db");
    let checkpoint = fs::read(&path).unwrap();
    // Keep the connection alive so the last commit stays in the WAL.
    let _writer = edit(
        dir.path(),
        "UPDATE fixture.meta SET value = '57' WHERE key = 'schema_version'",
    );
    let wal = dir.path().join("memory.db-wal");
    let committed = fs::read(&wal).unwrap();
    assert!(!committed.is_empty() && fs::read(path).unwrap() == checkpoint);
    assert_refused(dir.path());
    assert!(fs::read(wal).unwrap() == committed);
}

#[test]
fn recover_a_known_populated_layout_without_relabeling_its_vectors() {
    let dir = private();
    let id = populated(dir.path());
    drop(edit(
        dir.path(),
        "DELETE FROM fixture.meta WHERE key = 'palimpsest.vector_space'",
    ));
    assert_refused(dir.path());
    let original = fs::read(dir.path().join("memory.db")).unwrap();
    let target = private();
    assert!(matches!(
        Store::open_reusing_passages(target.path(), Hashed, dir.path()),
        Err(Error::IncompatibleStore)
    ));
    assert!(!target.path().join("memory.db").exists());
    let archive = target.path().join("snapshot");
    let restored = target.path().join("restored");
    assert_eq!(Store::export_snapshot(dir.path(), &archive).unwrap(), 1);
    assert_eq!(
        Store::restore_snapshot(&archive, &restored, Hashed).unwrap(),
        1
    );
    let mut store = Store::open(&restored, Hashed).unwrap();
    assert!(store.namespace("demo").unwrap().get(&id).is_ok());
    assert!(original == fs::read(dir.path().join("memory.db")).unwrap());
}

#[test]
fn recovery_never_drops_unsupported_records() {
    for state in [
        "source = 'external'",
        "storage_tier = 'cold'",
        "consolidation_status = 'tombstoned'",
        "erased_at = 123",
        "metadata = json_set(metadata, '$.unknown', 1)",
    ] {
        let dir = private();
        populated(dir.path());
        drop(edit(
            dir.path(),
            &format!(
                "DELETE FROM fixture.meta WHERE key = 'palimpsest.vector_space';
             UPDATE fixture.memories SET {state}"
            ),
        ));
        let before = fs::read(dir.path().join("memory.db")).unwrap();
        let target = private();
        let archive = target.path().join("snapshot");
        assert!(
            Store::export_snapshot(dir.path(), &archive).is_err(),
            "{state}"
        );
        assert!(!archive.exists());
        assert!(before == fs::read(dir.path().join("memory.db")).unwrap());
    }
}
