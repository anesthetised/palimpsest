use super::{Metadata, Namespace, Result, corrects, related_to};
use crate::{Change, Error};
use serde::Serialize;
use std::collections::BTreeMap;
use yantrikdb::{LinkDirection, LinkType, YantrikDbError as DbError};

// Keep both graph traversal and the number of witness IDs in a reply bounded.
const BUDGET: usize = 128;

#[derive(Debug, Serialize)]
pub struct ReviewPage {
    pub namespace: String,
    pub candidates: Vec<Candidate>,
    pub next_after: Option<String>,
    pub incomplete_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    pub origin_count: usize,
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Reason {
    CorrectedPremise { path: Vec<String> },
    RevisedPremise { path: Vec<String> },
    DisputedClaim { path: Vec<String> },
    Age { recorded_at: f64 },
    Contradiction { other_id: String },
    Unsummarized { related_ids: Vec<String> },
}

impl Namespace<'_> {
    /// Scan a window of records, including those with no actionable evidence.
    pub fn review(
        &self,
        before: Option<f64>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<ReviewPage> {
        if !(1..=50).contains(&limit) {
            return Err(Error::Invalid("limit must be between 1 and 50"));
        }
        if before.is_some_and(|t| !t.is_finite() || t < 0.) {
            return Err(Error::Invalid(
                "before must be a nonnegative Unix timestamp",
            ));
        }
        let mut ids = {
            let conn = self.db()?.conn();
            let mut stmt = conn
                .prepare_cached(
                    "SELECT m.rid FROM memories m
                 WHERE m.namespace = ?1 AND m.rid > ?2 AND m.consolidation_status = 'active'
                   AND NOT EXISTS (
                     SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
                       AND l.link_type = 'supersedes' AND l.status = 'active'
                       AND l.selection_state = 'selected')
                 ORDER BY m.rid LIMIT ?3",
                )
                .map_err(DbError::from)?;
            stmt.query_map((self.name, after.unwrap_or_default(), limit + 1), |r| {
                r.get::<_, String>(0)
            })
            .map_err(DbError::from)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(DbError::from)?
        };
        let next_after = (ids.len() > limit).then(|| ids[limit - 1].clone());
        ids.truncate(limit);
        let mut page = ReviewPage {
            namespace: self.name.into(),
            candidates: Vec::new(),
            next_after,
            incomplete_ids: Vec::new(),
        };
        for id in ids {
            match self.review_record(&id, before) {
                Ok(item) if !item.reasons.is_empty() => page.candidates.push(item),
                Ok(_) => (),
                Err(Error::IncompleteTraversal) => page.incomplete_ids.push(id),
                Err(err) => return Err(err),
            }
        }
        Ok(page)
    }

    fn review_record(&self, id: &str, before: Option<f64>) -> Result<Candidate> {
        let (_, meta, recorded_at) = self.read(id)?;
        let mut reasons = Vec::new();
        let origin_count = match meta {
            Metadata::Claim { .. } => {
                let proof = self.explain_with_limit(id, BUDGET)?;
                let mut remaining = BUDGET;
                for change in proof.reasons {
                    let path = change.path;
                    remaining = remaining
                        .checked_sub(path.len())
                        .ok_or(Error::IncompleteTraversal)?;
                    reasons.push(match change.change {
                        Change::Correction => Reason::CorrectedPremise { path },
                        Change::Revision => Reason::RevisedPremise { path },
                        Change::Contradiction => Reason::DisputedClaim { path },
                    });
                }
                if before.is_some_and(|cutoff| recorded_at < cutoff) {
                    reasons.push(Reason::Age { recorded_at });
                }
                proof.origins.len()
            }
            Metadata::Observation { origin, .. } => {
                let related_ids = self.unsummarized(id, origin)?;
                let count = 1 + related_ids.len();
                if !related_ids.is_empty() {
                    reasons.push(Reason::Unsummarized { related_ids });
                }
                count
            }
        };
        // Surface each stored disagreement once. Keep its partner out of
        // the candidate's supporting origin count.
        for other_id in
            self.directed_links(id, LinkDirection::Outbound, &LinkType::Contradicts, BUDGET)?
        {
            self.read(&other_id)?;
            reasons.push(Reason::Contradiction { other_id });
        }
        Ok(Candidate {
            id: id.into(),
            origin_count,
            reasons,
        })
    }

    fn unsummarized(&self, id: &str, origin: String) -> Result<Vec<String>> {
        let linked = self.directed_links(id, LinkDirection::Inbound, &related_to(), BUDGET)?;
        if linked.is_empty() || self.is_corrected(id)? {
            return Ok(vec![]);
        }
        // A shared summary for any copy covers that origin even when a
        // different copy was encountered first.
        let mut origins = BTreeMap::new();
        for other in linked {
            let (_, Metadata::Observation { origin: source, .. }, _) = self.read(&other)? else {
                continue;
            };
            if source == origin || self.is_corrected(&other)? {
                continue;
            }
            if self.has_summary(id, &other)? {
                origins.insert(source, None);
            } else {
                origins.entry(source).or_insert(Some(other));
            }
        }
        Ok(origins.into_values().flatten().collect())
    }

    fn is_corrected(&self, id: &str) -> Result<bool> {
        Ok(!self
            .directed_links(id, LinkDirection::Inbound, &corrects(), BUDGET)?
            .is_empty())
    }

    // Only a current claim that cites both reports directly covers the pair.
    fn has_summary(&self, a: &str, b: &str) -> Result<bool> {
        let conn = self.db()?.conn();
        let mut stmt = conn
            .prepare_cached(
                "SELECT EXISTS (
               SELECT 1 FROM record_links a
               JOIN record_links b ON b.source_rid = a.source_rid
               JOIN memories m ON m.rid = a.source_rid
               WHERE m.namespace = ?1 AND m.consolidation_status = 'active'
                 AND a.target_rid = ?2 AND b.target_rid = ?3
                 AND a.link_type = 'derived_from' AND b.link_type = 'derived_from'
                 AND a.status = 'active' AND b.status = 'active'
                 AND a.selection_state = 'selected' AND b.selection_state = 'selected'
                 AND NOT EXISTS (
                   SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
                     AND l.link_type = 'supersedes' AND l.status = 'active'
                     AND l.selection_state = 'selected'))",
            )
            .map_err(DbError::from)?;
        Ok(stmt
            .query_row((self.name, a, b), |r| r.get(0))
            .map_err(DbError::from)?)
    }
}
