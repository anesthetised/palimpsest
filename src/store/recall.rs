use super::{Metadata, Namespace, Result, corrects};
use crate::embedding::{Embedder, Embedding, Hashed, Role};
use crate::{Error, RecallHit, RecallMode, RecallPage, RecallReason, RecallVersion};
use std::collections::{BTreeSet, HashSet};
use yantrikdb::{LinkDirection, RecallQuery, YantrikDbError as DbError};

struct Candidate {
    id: String,
    excerpt: String,
    reason: RecallReason,
}

// Never turn a truncated source label into a plausible but incorrect citation.
fn label(value: String) -> Option<String> {
    (value.len() <= 1024).then_some(value)
}

fn excerpt(text: &str) -> String {
    text.trim().chars().take(240).collect()
}

// FTS5 limits snippets by token count. A single long token before the
// match can otherwise push the matching phrase out of the character budget.
fn lexical_excerpt(snippet: &str) -> String {
    const MARK: char = '\u{1f}';
    let (before, _) = snippet.split_once(MARK).unwrap_or_default();
    let skip = before.chars().count().saturating_sub(100);
    snippet
        .chars()
        .skip(skip)
        .filter(|c| *c != MARK)
        .take(240)
        .collect()
}

impl Namespace<'_> {
    /// Rank records, then resolve the matching keys under the same owner.
    /// Each key counts once, even when several current versions disagree.
    pub fn recall(
        &mut self,
        query: &str,
        limit: usize,
        mode: Option<RecallMode>,
    ) -> Result<RecallPage> {
        let query = query.trim();
        if query.is_empty() || query.len() > 4096 || query.contains('\0') {
            return Err(Error::Invalid(
                "expected a query of 1 to 4096 bytes without NUL",
            ));
        }
        if !(1..=20).contains(&limit) {
            return Err(Error::Invalid("limit must be between 1 and 20"));
        }
        let semantic = self.model.space() != Hashed.space();
        let mode = mode.unwrap_or(if semantic {
            RecallMode::Semantic
        } else {
            RecallMode::Lexical
        });
        // Allow several records to match the same key without unbounded overfetch.
        let budget = limit * 3;
        let candidates = match mode {
            RecallMode::Lexical => self.lexical(query, budget)?,
            RecallMode::Semantic if semantic => self.semantic(query, budget)?,
            RecallMode::Semantic => {
                return Err(Error::Embedding("semantic recall needs a semantic encoder"));
            }
        };
        let mut hits = Vec::new();
        let mut keys = HashSet::new();
        for candidate in candidates {
            let Some(hit) = self.resolve_candidate(candidate, &mut keys)? else {
                continue;
            };
            hits.push(hit);
            if hits.len() == limit {
                break;
            }
        }
        Ok(RecallPage {
            namespace: self.name.into(),
            mode,
            hits,
        })
    }

    fn resolve_candidate(
        &self,
        candidate: Candidate,
        keys: &mut HashSet<String>,
    ) -> Result<Option<RecallHit>> {
        let Candidate {
            id,
            excerpt: snippet,
            reason,
        } = candidate;
        let hit = match self.read(&id)?.1 {
            Metadata::Observation {
                origin,
                reported_by,
                ..
            } => {
                let corrected_by = self.links(&id, LinkDirection::Inbound, corrects())?;
                RecallHit::Observation {
                    id,
                    origin: label(origin),
                    reported_by: label(reported_by),
                    reason,
                    excerpt: snippet,
                    needs_review: !corrected_by.is_empty(),
                    corrected_by,
                }
            }
            Metadata::Claim { fact_key, .. } => {
                if keys.contains(&fact_key) {
                    return Ok(None);
                }
                let heads = self.resolve(&fact_key)?;
                // Older stores may admit historical matches in vector search.
                if !heads.iter().any(|head| head.id == id) {
                    return Ok(None);
                }
                keys.insert(fact_key.clone());
                let versions = heads
                    .into_iter()
                    .map(|head| RecallVersion {
                        excerpt: if head.id == id {
                            snippet.clone()
                        } else {
                            excerpt(&head.claim.text)
                        },
                        id: head.id,
                        needs_review: head.needs_review,
                    })
                    .collect();
                RecallHit::Claim {
                    key: fact_key,
                    matched_id: id,
                    reason,
                    versions,
                }
            }
        };
        Ok(Some(hit))
    }

    fn lexical(&self, query: &str, budget: usize) -> Result<Vec<Candidate>> {
        // Only literal words reach MATCH, even for operator-like user input.
        let words: BTreeSet<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(|w| format!("\"{}\"", w.to_lowercase()))
            .collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        if words.len() > 64 {
            return Err(Error::Invalid(
                "lexical recall accepts up to 64 distinct terms",
            ));
        }
        let expression = words.into_iter().collect::<Vec<_>>().join(" OR ");
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare_cached(
                "SELECT m.rid, snippet(memories_fts, 0, char(31), '', '…', 24)
                 FROM memories_fts JOIN memories m ON m.rowid = memories_fts.rowid
                 WHERE memories_fts MATCH ?1 AND m.namespace = ?2
                   AND m.consolidation_status = 'active'
                   AND NOT EXISTS (
                     SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
                       AND l.link_type = 'supersedes' AND l.status = 'active'
                       AND l.selection_state = 'selected')
                 ORDER BY rank, m.rid LIMIT ?3",
            )
            .map_err(DbError::from)?;
        let rows = stmt
            .query_map((&expression, self.name, budget), |row| {
                Ok(Candidate {
                    id: row.get(0)?,
                    excerpt: lexical_excerpt(&row.get::<_, String>(1)?),
                    reason: RecallReason::TermMatch,
                })
            })
            .map_err(DbError::from)?;
        Ok(rows
            .collect::<std::result::Result<_, _>>()
            .map_err(DbError::from)?)
    }

    fn semantic(&mut self, query: &str, budget: usize) -> Result<Vec<Candidate>> {
        let vector = Embedding::encode(self.model, Role::Query, query)?;
        let request = RecallQuery::new(vector.values)
            .namespace(self.name)
            .top_k(budget)
            .skip_reinforce();
        Ok(self
            .db
            .query(request)?
            .into_iter()
            .filter(|r| r.scores.similarity > 0.0)
            .map(|r| Candidate {
                id: r.rid,
                excerpt: excerpt(&r.text),
                reason: RecallReason::VectorMatch {
                    similarity: r.scores.similarity,
                },
            })
            .collect())
    }
}
