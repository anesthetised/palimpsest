//! An optional, bounded seed for a new index. The old database is never
//! opened by YantrikDB, which would run migrations and start recovery.
use super::{OwnerLock, Result, Store, compatibility, index};
use crate::Error;
use crate::embedding::{Embedder, Embedding, Hashed};
use rustix::process::geteuid;
use std::collections::HashMap;
use std::fs::{File, symlink_metadata};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use yantrikdb::YantrikDbError as DbError;

const MAX_ROWS: usize = 8192;
const MAX_VECTOR_BYTES: usize = 16 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Passages(HashMap<blake3::Hash, Embedding>);

impl Passages {
    fn key(namespace: &str, text: &str) -> blake3::Hash {
        // Length framing also works for namespaces and texts containing NUL.
        blake3::Hasher::new()
            .update(&(namespace.len() as u64).to_le_bytes())
            .update(namespace.as_bytes())
            .update(text.as_bytes())
            .finalize()
    }

    pub(super) fn get(&self, namespace: &str, text: &str) -> Option<&Embedding> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(&Self::key(namespace, text))
    }
}

pub(super) struct Source {
    pub(super) prior: compatibility::Prior,
    _lock: OwnerLock,
}

impl Source {
    pub(super) fn lock(dir: &Path) -> Result<Self> {
        let owner = geteuid().as_raw();
        let info = symlink_metadata(dir).map_err(Error::Io)?;
        if !info.is_dir() || info.uid() != owner || info.mode() & 0o077 != 0 {
            return Err(Error::Invalid(
                "expected a private passage source directory",
            ));
        }
        for name in ["owner.lock", "memory.db"] {
            let info = symlink_metadata(dir.join(name)).map_err(Error::Io)?;
            if !info.is_file() || info.uid() != owner || info.nlink() != 1 {
                return Err(Error::Invalid("expected regular passage source files"));
            }
        }
        let guard = File::open(dir.join("owner.lock")).map_err(Error::Io)?;
        let guard = OwnerLock::acquire(guard)?;
        // SQLite immutable mode ignores outstanding WAL and rollback journals.
        // Require a stopped, checkpointed store or a standalone SQLite backup.
        compatibility::regular(&dir.join("memory.db-shm"))?;
        for name in ["memory.db-wal", "memory.db-journal"] {
            if compatibility::regular(&dir.join(name))?.is_some_and(|len| len > 0) {
                return Err(Error::Invalid("passage source needs a checkpoint"));
            }
        }
        let path = dir.canonicalize().map_err(Error::Io)?.join("memory.db");
        Ok(Self {
            prior: compatibility::inspect(&path, true)?,
            _lock: guard,
        })
    }

    pub(super) fn load(self, store: &Store) -> Result<Passages> {
        let space = store.vector_space();
        if space == Hashed.space() || space.dimensions > MAX_VECTOR_BYTES / 4 {
            return Err(Error::Embedding(
                "passage reuse needs a supported semantic encoder",
            ));
        }
        let width = space.dimensions * 4;
        let limit = MAX_ROWS.min(MAX_VECTOR_BYTES / width);
        let tag = serde_json::to_string(&space).map_err(Error::Metadata)?;
        if self.prior.space.as_ref() != Some(&tag) {
            return Err(Error::Embedding("incompatible passage source vector space"));
        }
        let hidden = super::visibility::hidden(&self.prior.db, "prior")?;
        let hidden = serde_json::to_string(&hidden).map_err(Error::Metadata)?;
        let generation = self.prior.generation;
        let conn = self.prior.db.conn();
        let mut passages = Passages::default();
        {
            // Stream in physical order so SQLite never sorts source text and vectors.
            let mut statement = conn
                .prepare(
                    "SELECT namespace, text, embedding FROM prior.memories NOT INDEXED
                 WHERE source = 'palimpsest' AND type = 'episodic'
                   AND consolidation_status = 'active' AND storage_tier = 'hot'
                   AND embedding_new IS NULL AND COALESCE(embedding_generation, 0) = ?1
                   AND (embedding_model IS NULL OR embedding_model = ?2)
                   AND typeof(embedding) = 'blob' AND length(embedding) = ?3
                   AND length(CAST(namespace AS BLOB)) + length(CAST(text AS BLOB)) <= ?4
                   AND rid NOT IN (SELECT value FROM json_each(?6))
                 ORDER BY rowid LIMIT ?5",
                )
                .map_err(DbError::from)?;
            let rows = statement
                .query_map(
                    (generation, &tag, width, MAX_INPUT_BYTES, limit, &hidden),
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Vec<u8>>(2)?,
                        ))
                    },
                )
                .map_err(DbError::from)?;
            for row in rows {
                let (namespace, text, bytes) = row.map_err(DbError::from)?;
                if let Ok(passage) = index::decode(space, &bytes) {
                    passages.0.insert(Passages::key(&namespace, &text), passage);
                }
            }
        }
        Ok(passages)
    }
}
