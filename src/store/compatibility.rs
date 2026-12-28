//! YantrikDB runs DDL, migrations and recovery even on an ordinary open.
//! Inspect existing files under the owner lock before handing one to it.
use super::Result;
use crate::Error;
use crate::embedding::Space;
use std::fmt::Write;
use std::io::ErrorKind;
use std::path::Path;
use yantrikdb::{YantrikDB, schema::SCHEMA_VERSION};

// Revisit the reader and snapshot recovery path with each backend change.
// In particular, never give a schema 56 store to the v58 startup migration.
const _: () = assert!(SCHEMA_VERSION == 58);

#[derive(PartialEq)]
pub(super) enum Open {
    Owner,
    Fresh,
    Reindex,
}

pub(super) fn regular(path: &Path) -> Result<Option<u64>> {
    match crate::platform::regular_size(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(Error::IncompatibleStore),
        Err(e) => Err(Error::Io(e)),
        Ok(size) => Ok(Some(size)),
    }
}

pub(super) fn open(dir: &Path, space: Space, mode: Open) -> Result<YantrikDB> {
    // Use the same absolute path for inspection and open. A relative path
    // starting with "file:" would otherwise be interpreted as a SQLite URI.
    let path = crate::platform::database_path(dir).map_err(Error::Io)?;
    let existing = regular(&path)?.is_some();
    let wal = regular(&dir.join("memory.db-wal"))?;
    let shm = regular(&dir.join("memory.db-shm"))?;
    let journal = regular(&dir.join("memory.db-journal"))?;
    let has_sidecar = wal.is_some() || shm.is_some() || journal.is_some();
    if mode == Open::Fresh && (existing || has_sidecar) {
        return Err(Error::Invalid("passage reuse requires a new database"));
    }
    let wanted = serde_json::to_string(&space).map_err(Error::Metadata)?;
    if existing {
        if journal.is_some_and(|len| len > 0) {
            return Err(Error::IncompatibleStore);
        }
        // Immutable mode would ignore the last committed frames after a crash.
        let prior = inspect(&path, wal.unwrap_or(0) == 0)?;
        let tag = prior.space.ok_or(Error::IncompatibleStore)?;
        if mode != Open::Reindex && tag != wanted {
            return Err(Error::Embedding(
                "vector space mismatch. Use the original encoder or run reindex",
            ));
        }
    } else if has_sidecar {
        return Err(Error::IncompatibleStore);
    }
    let db = YantrikDB::new(
        path.to_str()
            .ok_or(Error::Invalid("invalid database path"))?,
        space.dimensions,
    )?;
    if !existing {
        db.conn()
            .execute(super::index::SET_SPACE, [wanted])
            .map_err(yantrikdb::YantrikDbError::from)?;
    }
    Ok(db)
}

pub(super) struct Prior {
    pub(super) db: YantrikDB,
    pub(super) space: Option<String>,
    pub(super) generation: u64,
}

/// Only logical export can recover a populated pre-release store without an
/// encoder tag. The caller must validate every record and link before export.
pub(super) fn inspect(path: &Path, immutable: bool) -> Result<Prior> {
    #[cfg(unix)]
    let mut uri = String::from("file:");
    // SQLite's local drive URI starts with three slashes, e.g. file:///C:/data.
    #[cfg(windows)]
    let mut uri = String::from("file:///");

    for &byte in path.as_os_str().as_encoded_bytes() {
        #[cfg(windows)]
        let byte = if byte == b'\\' { b'/' } else { byte };
        if byte.is_ascii_alphanumeric()
            || b"/._-".contains(&byte)
            || (cfg!(windows) && byte == b':')
        {
            uri.push(byte as char);
        } else {
            write!(uri, "%{byte:02X}").unwrap();
        }
    }
    uri.push_str("?mode=ro");
    if immutable {
        uri.push_str("&immutable=1");
    }
    // The pinned backend exposes SQLite through conn(). Only this in-memory
    // reference database is initialized. Never run backend setup on prior.
    let db = YantrikDB::new(":memory:", 1)?;
    let conn = db.conn();
    conn.execute("ATTACH DATABASE ?1 AS prior", [uri])
        .map_err(|_| Error::IncompatibleStore)?;
    for pragma in ["PRAGMA prior.user_version", "PRAGMA prior.application_id"] {
        let version: i64 = conn
            .query_row(pragma, [], |row| row.get(0))
            .map_err(|_| Error::IncompatibleStore)?;
        if version != 0 {
            return Err(Error::IncompatibleStore);
        }
    }
    // A version string alone cannot distinguish a partial installation or
    // unknown extensions. Compare definitions, ignoring physical page numbers
    // and SQLite's internal objects (e.g. ANALYZE statistics).
    let compatible: bool = conn
        .query_row(
            "WITH expected AS (SELECT type, name, tbl_name, sql FROM main.sqlite_schema
                               WHERE name NOT GLOB 'sqlite_*'),
                  actual AS (SELECT type, name, tbl_name, sql FROM prior.sqlite_schema
                             WHERE name NOT GLOB 'sqlite_*')
             SELECT NOT EXISTS(SELECT * FROM expected EXCEPT SELECT * FROM actual)
                AND NOT EXISTS(SELECT * FROM actual EXCEPT SELECT * FROM expected)",
            [],
            |row| row.get(0),
        )
        .map_err(|_| Error::IncompatibleStore)?;
    if !compatible {
        return Err(Error::IncompatibleStore);
    }
    // Two index ranges on the non-null source field avoid a full read of
    // the memory graph. Never adopt another application's YantrikDB rows.
    let (space, raw_generation): (Option<String>, String) = conn
        .query_row(
            "SELECT (SELECT value FROM prior.meta WHERE key = 'palimpsest.vector_space') AS tag,
                    (SELECT value FROM prior.meta WHERE key = 'active_generation')
             WHERE (SELECT value FROM prior.meta WHERE key = 'schema_version') = ?1
               AND NOT EXISTS(SELECT 1 FROM prior.meta
                              WHERE key IN ('erase_backfill_467', 'erase_scrub_467')
                                AND value = 'pending')
               AND NOT EXISTS(SELECT 1 FROM prior.meta
                              WHERE key GLOB 'palimpsest.*' AND key NOT IN ('palimpsest.vector_space', 'palimpsest.visibility.v1'))
               AND NOT EXISTS(SELECT 1 FROM prior.memories
                              WHERE source < 'palimpsest' OR source > 'palimpsest')
               AND ((tag IS NULL AND EXISTS (SELECT 1 FROM prior.memories))
                    OR (json_valid(tag)
                        AND json_type(tag, '$.provider') = 'text'
                        AND json_type(tag, '$.revision') = 'text'
                        AND json_type(tag, '$.preprocessing') = 'text'
                        AND json_type(tag, '$.dimensions') = 'integer'
                        AND json_extract(tag, '$.dimensions') > 0
                        AND (SELECT count(*) FROM json_each(tag)) = 4))",
            [SCHEMA_VERSION.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| Error::IncompatibleStore)?;
    let generation = raw_generation
        .parse::<u64>()
        .map_err(|_| Error::IncompatibleStore)?;
    if generation.to_string() != raw_generation || generation > i64::MAX as u64 {
        return Err(Error::IncompatibleStore);
    }
    drop(conn);
    Ok(Prior {
        db,
        space,
        generation,
    })
}
