//! Exactly one vector space per store. A rebuild owns the store exclusively
//! and closes it before anyone can query the old in-memory index.
use super::{Namespace, Result, Store, recall::validate_query};
use crate::embedding::{Embedder, Embedding, Hashed, Role, Space};
use crate::{Error, RecordScore, ScoreResult};
use std::collections::HashSet;
use std::path::Path;
use yantrikdb::{YantrikDB, YantrikDbError as DbError};

pub(super) const SET_SPACE: &str =
    "INSERT OR REPLACE INTO meta(key, value) VALUES ('palimpsest.vector_space', ?1)";

// Ordinary writes carry a generation. Reindexed records also carry the space tag.
pub(super) fn read_passage(
    db: &YantrikDB,
    space: Space,
    generation: u64,
    namespace: &str,
    id: &str,
) -> Result<Option<Embedding>> {
    let conn = db.conn();
    let row = conn
        .prepare_cached(
            "SELECT embedding, COALESCE(embedding_generation, 0) = ?3 AND
                    (embedding_model IS NULL OR embedding_model =
                      (SELECT value FROM meta WHERE key = 'palimpsest.vector_space'))
             FROM memories
             WHERE namespace = ?1 AND rid = ?2 AND consolidation_status = 'active'",
        )
        .map_err(DbError::from)?
        .query_map((namespace, id, generation), |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, bool>(1)?))
        })
        .map_err(DbError::from)?
        .next()
        .transpose()
        .map_err(DbError::from)?;
    let Some((blob, compatible)) = row else {
        return Ok(None);
    };
    if !compatible {
        return Err(Error::Embedding("incompatible stored vector"));
    }
    decode(space, &blob).map(Some)
}

pub(super) fn decode(space: Space, blob: &[u8]) -> Result<Embedding> {
    let (chunks, rest) = blob.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(Error::Embedding("invalid stored vector"));
    }
    let values = chunks.iter().map(|b| f32::from_le_bytes(*b)).collect();
    Embedding::new(space, values)
}

impl Namespace<'_> {
    /// Compare exact versions in input order without ranking or reinforcing them.
    pub fn score(&mut self, query: &str, ids: &[String]) -> Result<ScoreResult> {
        let query = validate_query(query)?;
        if !(1..=256).contains(&ids.len()) {
            return Err(Error::Invalid("expected 1 to 256 record IDs"));
        }
        if ids
            .iter()
            .any(|id| id.trim().is_empty() || id.len() > 128 || id.contains('\0'))
        {
            return Err(Error::Invalid(
                "expected record IDs of 1 to 128 bytes without NUL",
            ));
        }
        if self.model.space() == Hashed.space() {
            return Err(Error::Embedding("scoring needs a semantic encoder"));
        }
        let generation = self.canonical.search_generation();
        let query = Embedding::encode(self.model, Role::Query, query)?;
        let mut scores = Vec::new();
        let mut unavailable_ids = Vec::new();
        let mut seen = HashSet::new();
        let db = self.db()?;
        let index_generation = db.search_generation();
        for id in ids {
            if !seen.insert(id) {
                continue;
            }
            match read_passage(db, query.space(), index_generation, self.name, id)? {
                Some(passage) => scores.push(RecordScore {
                    id: id.clone(),
                    similarity: query.similarity(&passage)?,
                }),
                // Only repeat the caller's input. Even a made-up ID must
                // have the same outcome with or without a visibility index.
                None => unavailable_ids.push(id.clone()),
            }
        }
        Ok(ScoreResult {
            namespace: self.name.into(),
            generation,
            scores,
            complete: unavailable_ids.is_empty(),
            unavailable_ids,
        })
    }
}

impl Store {
    pub fn vector_space(&self) -> Space {
        self.model.space()
    }

    pub fn embed_query(&mut self, text: &str) -> Result<Embedding> {
        Embedding::encode(self.model.as_mut(), Role::Query, text)
    }

    /// Read the stored vector without running inference or exposing other namespaces.
    pub fn passage(&self, namespace: &str, id: &str) -> Result<Embedding> {
        let db = match &self.view {
            Some(view) => view.db()?,
            None => &self.db,
        };
        read_passage(
            db,
            self.vector_space(),
            db.search_generation(),
            namespace,
            id,
        )?
        .ok_or(Error::Invalid("unknown record in this namespace"))
    }

    /// Rebuild all namespaces, including superseded versions. A failed
    /// inference or an interrupted transaction leaves the original space intact.
    pub fn reindex(dir: &Path, model: impl Embedder + 'static) -> Result<usize> {
        let mut store = Self::acquire(dir, model, super::compatibility::Open::Reindex)?;
        let tag = serde_json::to_string(&store.vector_space()).map_err(Error::Metadata)?;
        let hidden = super::visibility::hidden(&store.db, "main")?;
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
                count += usize::from(!hidden.contains(&id));
                update
                    .execute((blob, &tag, generation, id))
                    .map_err(DbError::from)?;
            }
        }
        tx.execute(SET_SPACE, [tag]).map_err(DbError::from)?;
        tx.commit().map_err(DbError::from)?;
        Ok(count)
    }
}
