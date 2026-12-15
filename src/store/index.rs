//! Exactly one vector space per store. A rebuild owns the store exclusively
//! and closes it before anyone can query the old in-memory index.
use super::{Result, Store};
use crate::Error;
use crate::embedding::{Embedder, Embedding, Hashed, Role, Space};
use std::path::Path;
use yantrikdb::YantrikDbError as DbError;

const SET_SPACE: &str =
    "INSERT OR REPLACE INTO meta(key, value) VALUES ('palimpsest.vector_space', ?1)";

impl Store {
    pub fn vector_space(&self) -> Space {
        self.model.space()
    }

    pub(super) fn check_space(&self) -> Result<()> {
        let conn = self.db.conn();
        let wanted = serde_json::to_string(&self.vector_space()).map_err(Error::Metadata)?;
        let (stored, populated) = conn
            .query_row(
                "SELECT (SELECT value FROM meta WHERE key = 'palimpsest.vector_space'),
                    EXISTS(SELECT 1 FROM memories)",
                [],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?)),
            )
            .map_err(DbError::from)?;
        let compatible = match &stored {
            Some(tag) => *tag == wanted,
            None => !populated || self.vector_space() == Hashed.space(),
        };
        if !compatible {
            return Err(Error::Embedding(
                "vector space mismatch. Use the original encoder or run reindex",
            ));
        }
        if stored.is_none() {
            conn.execute(SET_SPACE, [wanted]).map_err(DbError::from)?;
        }
        Ok(())
    }

    pub fn embed_query(&mut self, text: &str) -> Result<Embedding> {
        Embedding::encode(self.model.as_mut(), Role::Query, text)
    }

    /// Read the stored vector without running inference or exposing other namespaces.
    pub fn passage(&self, namespace: &str, id: &str) -> Result<Embedding> {
        let conn = self.db.conn();
        let blob = conn
            .prepare_cached(
                "SELECT embedding FROM memories
                 WHERE namespace = ?1 AND rid = ?2 AND consolidation_status = 'active'",
            )
            .map_err(DbError::from)?
            .query_map([namespace, id], |row| row.get::<_, Vec<u8>>(0))
            .map_err(DbError::from)?
            .next()
            .transpose()
            .map_err(DbError::from)?
            .ok_or(Error::Invalid("unknown record in this namespace"))?;
        let (chunks, rest) = blob.as_chunks::<4>();
        if !rest.is_empty() {
            return Err(Error::Embedding("invalid stored vector"));
        }
        let values = chunks.iter().map(|b| f32::from_le_bytes(*b)).collect();
        Embedding::new(self.vector_space(), values)
    }

    /// Rebuild all namespaces, including superseded versions. A failed
    /// inference or an interrupted transaction leaves the original space intact.
    pub fn reindex(dir: &Path, model: impl Embedder + 'static) -> Result<usize> {
        let mut store = Self::acquire(dir, model)?;
        let tag = serde_json::to_string(&store.vector_space()).map_err(Error::Metadata)?;
        let mut conn = store.db.conn();
        let tx = conn.transaction().map_err(DbError::from)?;
        // Only the plain, unchunked records written by Palimpsest are supported.
        let unsupported: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM memories WHERE source IS NOT 'palimpsest' OR storage_tier = 'cold'
                 OR consolidation_status != 'active' OR embedding_new IS NOT NULL
                 OR length(embedding) IS NOT ?1)
                 OR EXISTS(SELECT 1 FROM memory_chunks)",
                [store.vector_space().dimensions * 4],
                |r| r.get(0),
            )
            .map_err(DbError::from)?;
        if unsupported {
            return Err(Error::Embedding("unsupported storage layout for reindex"));
        }
        let generation: i64 = tx
            .query_row(
                "UPDATE meta SET value = CAST(value AS INTEGER) + 1
                 WHERE key = 'active_generation' RETURNING CAST(value AS INTEGER)",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)?;
        let mut count = 0;
        {
            let mut select = tx
                .prepare("SELECT rid, text FROM memories ORDER BY rid")
                .map_err(DbError::from)?;
            let mut update = tx
                .prepare(
                    "UPDATE memories SET embedding = ?1, embedding_model = ?2,
                     embedding_generation = ?3 WHERE rid = ?4",
                )
                .map_err(DbError::from)?;
            let rows = select
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(DbError::from)?;
            for row in rows {
                let (id, text) = row.map_err(DbError::from)?;
                let vector = Embedding::encode(store.model.as_mut(), Role::Passage, &text)?;
                let blob: Vec<_> = vector.values.iter().flat_map(|x| x.to_le_bytes()).collect();
                count += update
                    .execute((blob, &tag, generation, id))
                    .map_err(DbError::from)?;
            }
        }
        tx.execute(SET_SPACE, [tag]).map_err(DbError::from)?;
        tx.commit().map_err(DbError::from)?;
        Ok(count)
    }
}
