use super::{Candidate, DbError, Namespace, RecallReason, Result, excerpt, lexical_excerpt};
use crate::{Error, TimelineEntry, TimelinePage};

impl Namespace<'_> {
    /// Page through matching reports and current claim versions in recording order.
    /// Ties use the record ID. Each call sees the owner's current state.
    pub fn timeline(
        &self,
        query: Option<&str>,
        before: Option<f64>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<TimelinePage> {
        super::validate_limit(limit)?;
        let query = query.map(super::validate_query).transpose()?;
        if before.is_some_and(|time| !time.is_finite() || time < 0.) {
            return Err(Error::Invalid("expected a nonnegative Unix timestamp"));
        }
        // Read the cursor time from the store, never from a rounded JSON timestamp.
        let time = after.map(|id| self.read(id).map(|r| r.2)).transpose()?;
        // FTS operators and quotes inside the query are part of one phrase.
        let phrase = query.map(|q| format!("\"{}\"", q.replace('"', "\"\"")));
        let (projection, join, filter) = if phrase.is_some() {
            (
                "snippet(memories_fts, 0, char(31), '', '…', 24)",
                "JOIN memories_fts ON memories_fts.rowid = m.rowid",
                "AND memories_fts MATCH ?6",
            )
        } else {
            ("substr(m.text, 1, 240)", "", "AND ?6 IS NULL")
        };
        let sql = format!(
            "SELECT m.rid, m.created_at, {projection}
             FROM memories m {join}
             WHERE m.namespace = ?1 AND m.consolidation_status = 'active'
               AND (?2 IS NULL OR m.created_at < ?2)
               AND (?3 IS NULL OR (m.created_at, m.rid) < (?3, ?4))
               AND NOT EXISTS (
                 SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
                   AND l.link_type = 'supersedes' AND l.status = 'active'
                   AND l.selection_state = 'selected')
               {filter}
             ORDER BY m.created_at DESC, m.rid DESC LIMIT ?5"
        );
        let mut rows = {
            let conn = self.db()?.conn();
            let mut stmt = conn.prepare_cached(&sql).map_err(DbError::from)?;
            let rows = stmt
                .query_map(
                    (self.name, before, time, after, limit + 1, &phrase),
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, f64>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .map_err(DbError::from)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()
                .map_err(DbError::from)?
        };
        let next_after = (rows.len() > limit).then(|| rows[limit - 1].0.clone());
        rows.truncate(limit);
        let mut hits = Vec::with_capacity(rows.len());
        for (id, recorded_at, text) in rows {
            let (reason, excerpt) = if phrase.is_some() {
                (RecallReason::PhraseMatch, lexical_excerpt(&text))
            } else {
                (RecallReason::Recent, excerpt(&text))
            };
            let hit = self
                .resolve_candidate(
                    Candidate {
                        id,
                        reason,
                        excerpt,
                    },
                    None,
                )?
                .ok_or(Error::Invalid("timeline record is no longer current"))?;
            hits.push(TimelineEntry { recorded_at, hit });
        }
        Ok(TimelinePage {
            namespace: self.name.into(),
            hits,
            next_after,
        })
    }
}
