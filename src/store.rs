mod compatibility;
mod context;
mod impact;
mod index;
mod recall;
mod reuse;
mod review;
mod snapshot;
mod visibility;
use crate::embedding::{Embedder, Embedding, Role};
use crate::{Assessment, Basis, Change, Claim, Error, Explanation, Observation, ReviewReason};
use crate::{KeyPage, KeySummary, Record, Write};
pub use context::{EvidenceContext, EvidenceItem};
pub use impact::{Dependent, Impact};
pub use review::{Candidate as ReviewCandidate, Reason as CandidateReason, ReviewPage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fs::{File, TryLockError};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
pub use visibility::VisibilityChange;
use yantrikdb::engine::materializer::{AllWorkerGuards, spawn_all_workers};
use yantrikdb::{
    LinkDirection, LinkType, RecordLink, YantrikDB, YantrikDbError, fact_key::normalize_fact_key,
};

type Result<T> = std::result::Result<T, Error>;
const LIMIT: usize = 1024;

// The upstream validation error contains the supplied key. Keep it out of replies.
fn fact_key(input: &str) -> Result<String> {
    normalize_fact_key(input).map_err(|_| Error::Invalid(
        "expected a key matching [a-z0-9][a-z0-9._/-]{2,127} after trimming and lowercasing. Use recall for questions or discover to list keys",
    ))
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Metadata {
    Observation {
        origin: String,
        reported_by: String,
        occurred_at: Option<i64>,
    },
    Claim {
        fact_key: String,
        author: String,
        assessment: Assessment,
    },
}

pub struct Store {
    // Drop in order: join workers, close the database, then release ownership.
    workers: Option<AllWorkerGuards>,
    view: Option<visibility::View>,
    db: Arc<YantrikDB>,
    model: Box<dyn Embedder>,
    passages: reuse::Passages,
    _lock: OwnerLock,
}

impl Store {
    /// One encoder per owner. All namespaces share the same vector space.
    pub fn open(dir: &Path, model: impl Embedder + 'static) -> Result<Self> {
        Self::open_inner(dir, model, None)
    }

    /// Build a new store with a bounded set of passage vectors from a stopped
    /// local owner. No source records, identities or links are imported.
    pub fn open_reusing_passages(
        dir: &Path,
        model: impl Embedder + 'static,
        source: &Path,
    ) -> Result<Self> {
        let source = reuse::Source::lock(source)?;
        if source.prior.space.is_none() {
            return Err(Error::IncompatibleStore);
        }
        Self::open_inner(dir, model, Some(source))
    }

    fn open_inner(
        dir: &Path,
        model: impl Embedder + 'static,
        source: Option<reuse::Source>,
    ) -> Result<Self> {
        let mode = if source.is_some() {
            compatibility::Open::Fresh
        } else {
            compatibility::Open::Owner
        };
        let mut store = Self::acquire(dir, model, mode)?;
        if let Some(source) = source {
            store.passages = source.load(&store)?;
        }
        store.view = visibility::View::open(&store.db, store.vector_space())?;
        // One serialized writer needs one oplog worker and the vector compactor.
        // Offline reindexing uses acquire directly and must stay exclusive.
        store.workers = Some(spawn_all_workers(&store.db, 1));
        Ok(store)
    }

    fn acquire(
        dir: &Path,
        model: impl Embedder + 'static,
        mode: compatibility::Open,
    ) -> Result<Self> {
        let space = model.space();
        if space.dimensions == 0 {
            return Err(Error::Embedding("unsupported vector dimension"));
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("owner.lock"))
            .map_err(Error::Io)?;
        let guard = OwnerLock::acquire(file)?;
        let db = compatibility::open(dir, space, mode)?;
        Ok(Self {
            workers: None,
            view: None,
            db: Arc::new(db),
            model: Box::new(model),
            passages: Default::default(),
            _lock: guard,
        })
    }

    pub fn namespace<'a>(&'a mut self, name: &'a str) -> Result<Namespace<'a>> {
        if name.trim().is_empty() || name.trim() != name {
            return Err(Error::Invalid("invalid namespace"));
        }
        Ok(Namespace {
            canonical: &self.db,
            view: self.view.as_mut(),
            model: self.model.as_mut(),
            passages: &self.passages,
            name,
            receipt: None,
        })
    }
}

/// Keep this guard last so the database closes before ownership is released.
struct OwnerLock {
    file: File,
    pid: u32,
}

impl OwnerLock {
    fn acquire(file: File) -> Result<Self> {
        file.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => Error::Busy,
            TryLockError::Error(e) => Error::Io(e),
        })?;
        Ok(Self {
            file,
            pid: std::process::id(),
        })
    }
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        // A concurrent fork can keep the open file description alive until exec.
        // Only the acquiring process may release the shared lock explicitly.
        if self.pid == std::process::id() {
            let _ = self.file.unlock();
        }
    }
}

pub struct Namespace<'a> {
    canonical: &'a YantrikDB,
    view: Option<&'a mut visibility::View>,
    model: &'a mut dyn Embedder,
    passages: &'a reuse::Passages,
    name: &'a str,
    receipt: Option<Receipt<'a>>,
}

#[derive(Serialize)]
struct Receipt<'a> {
    id: &'a str,
    digest: String,
}

fn with_backpressure<T>(write: impl Fn() -> std::result::Result<T, YantrikDbError>) -> Result<T> {
    // Backpressure rejects admission before commit. Give the workers time
    // to drain a burst without repeating inference or retrying other errors.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut result = write();
    while let Err(YantrikDbError::Backpressure { retry_after_ms, .. }) = &result {
        let delay = Duration::from_millis(*retry_after_ms);
        if delay >= deadline.saturating_duration_since(Instant::now()) {
            break;
        }
        std::thread::sleep(delay);
        result = write();
    }
    Ok(result?)
}

fn validate_request_id(request_id: &str) -> Result<()> {
    if request_id.is_empty()
        || request_id.len() > 128
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
    {
        return Err(Error::Invalid(
            "expected a 1-128 character ASCII request ID",
        ));
    }
    Ok(())
}

fn edge(target: &str, link_type: LinkType) -> RecordLink {
    RecordLink {
        target_rid: target.to_owned(),
        link_type,
    }
}

fn related_to() -> LinkType {
    LinkType::Custom("related_to".into())
}

fn corrects() -> LinkType {
    LinkType::Custom("corrects".into())
}

impl Namespace<'_> {
    fn db(&self) -> Result<&YantrikDB> {
        match &self.view {
            Some(view) => view.db(),
            None => Ok(self.canonical),
        }
    }

    // YantrikDB::get can label a record as used for ranking. Inspecting
    // evidence must not send that signal, even for an out-of-scope ID.
    fn read(&self, id: &str) -> Result<(String, Metadata, f64)> {
        let conn = self.db()?.conn();
        let mut stmt = conn
            .prepare_cached(
                "SELECT text, metadata, created_at FROM memories
                 WHERE namespace = ?1 AND rid = ?2 AND consolidation_status = 'active'",
            )
            .map_err(yantrikdb::YantrikDbError::from)?;
        let (text, metadata, recorded_at) = stmt
            .query_map([self.name, id], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?))
            })
            .map_err(yantrikdb::YantrikDbError::from)?
            .next()
            .transpose()
            .map_err(yantrikdb::YantrikDbError::from)?
            .ok_or(Error::Invalid("unknown record in this namespace"))?;
        Ok((
            text,
            serde_json::from_str(&metadata).map_err(Error::Metadata)?,
            recorded_at,
        ))
    }

    fn insert(&mut self, text: &str, meta: Metadata, edges: &[RecordLink]) -> Result<String> {
        self.db()?;
        if text.trim().is_empty() {
            return Err(Error::Invalid("empty record"));
        }
        let (kind, prior) = match meta {
            Metadata::Observation { .. } => ("episodic", self.passages.get(self.name, text)),
            Metadata::Claim { .. } => ("semantic", None),
        };
        let mut json = serde_json::to_value(meta).map_err(Error::Metadata)?;
        if let Some(receipt) = &self.receipt {
            json["palimpsest_request"] = serde_json::to_value(receipt).map_err(Error::Metadata)?;
        }
        let encoded;
        let vector = match prior {
            Some(passage) => passage,
            None => {
                encoded = Embedding::encode(self.model, Role::Passage, text)?;
                &encoded
            }
        };
        // Storage ranking defaults are independent of the author's assessment.
        let write = || {
            self.canonical.record_with_links(
                text,
                kind,
                0.5,
                0.,
                604800.,
                &json,
                &vector.values,
                self.name,
                0.5,
                "general",
                "palimpsest",
                None,
                edges,
            )
        };

        let id = with_backpressure(write)?;
        if let Some(view) = &mut self.view {
            view.append(self.canonical, self.model.space(), &id)?;
        }
        Ok(id)
    }

    fn lookup_request(&self, request_id: &str) -> Result<Option<(String, String)>> {
        let visible = self.db()?;
        let connection = self.canonical.conn();
        let mut statement = connection
            .prepare_cached(
                "SELECT rid, json_extract(metadata, '$.palimpsest_request.digest')
             FROM memories WHERE namespace = ?1
             AND json_extract(metadata, '$.palimpsest_request.id') = ?2",
            )
            .map_err(yantrikdb::YantrikDbError::from)?;
        let prior = statement
            .query_map([self.name, request_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(yantrikdb::YantrikDbError::from)?
            .next()
            .transpose()
            .map_err(yantrikdb::YantrikDbError::from)?;
        if let Some((id, _)) = &prior
            && self.view.is_some()
            && !visible
                .conn()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM memories WHERE rid=?1
                    AND json_extract(metadata, '$.palimpsest_request.id') = ?2)",
                    [id.as_str(), request_id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(YantrikDbError::from)?
        {
            // Reserve the original request without confirming a hidden record
            // or letting a guessed target be checked against a trimmed link.
            return Err(Error::RequestMismatch);
        }
        Ok(prior)
    }

    /// Replaying the same logical write returns the original record ID, even
    /// after a revision. Suppressed records and links reserve their request
    /// IDs but reject replay until recovery.
    pub fn write_once(&mut self, request_id: &str, write: Write) -> Result<String> {
        validate_request_id(request_id)?;
        let bytes = serde_json::to_vec(&write).map_err(Error::Metadata)?;
        let digest = blake3::hash(&bytes).to_hex().to_string();
        // Look up historical versions too, before checking the expected heads.
        // The receipt lives in the same commit as the record and its edges.
        let prior = self.lookup_request(request_id)?;
        if let Some((rid, old)) = prior {
            return if old == digest {
                Ok(rid)
            } else {
                Err(Error::RequestMismatch)
            };
        }
        let mut writer = Namespace {
            canonical: self.canonical,
            view: self.view.as_deref_mut(),
            model: self.model,
            passages: self.passages,
            name: self.name,
            receipt: Some(Receipt {
                id: request_id,
                digest,
            }),
        };
        match write {
            Write::Observe {
                report,
                correction,
                contradicts,
                related_to,
            } => writer.observe_with_links(
                report,
                correction.as_deref(),
                contradicts.as_deref(),
                related_to.as_deref(),
            ),
            Write::Derive { key, claim } => writer.derive(&key, claim),
            Write::Revise {
                key,
                expected,
                claim,
            } => writer.revise(&key, &expected, claim),
        }
    }

    pub fn observe(&mut self, report: Observation, correction: Option<&str>) -> Result<String> {
        self.observe_with_links(report, correction, None, None)
    }

    pub fn observe_with_links(
        &mut self,
        report: Observation,
        correction: Option<&str>,
        contradicts: Option<&str>,
        related: Option<&str>,
    ) -> Result<String> {
        let Observation {
            text,
            origin,
            reported_by,
            occurred_at,
        } = report;
        if origin.trim().is_empty() || reported_by.trim().is_empty() {
            return Err(Error::Invalid("a report needs an origin and attribution"));
        }
        let mut edges = Vec::new();
        if let Some(target) = correction {
            if !matches!(self.read(target)?.1, Metadata::Observation { .. }) {
                return Err(Error::Invalid("correction target must be an observation"));
            }
            edges.push(edge(target, corrects()));
        }
        if let Some(target) = contradicts {
            if Some(target) == correction {
                return Err(Error::Invalid(
                    "a correction cannot also dispute the same record",
                ));
            }
            self.read(target)?;
            edges.push(edge(target, LinkType::Contradicts));
        }
        if let Some(target) = related {
            if !matches!(self.read(target)?.1, Metadata::Observation { .. }) {
                return Err(Error::Invalid("related_to requires an observation"));
            }
            edges.push(edge(target, related_to()));
        }
        self.insert(
            &text,
            Metadata::Observation {
                origin,
                reported_by,
                occurred_at,
            },
            &edges,
        )
    }

    pub fn derive(&mut self, key: &str, claim: Claim) -> Result<String> {
        self.write_claim(key, &[], claim)
    }

    pub fn revise(&mut self, key: &str, expected: &[String], claim: Claim) -> Result<String> {
        if expected.is_empty() {
            return Err(Error::Invalid("a revision needs a predecessor"));
        }
        self.write_claim(key, expected, claim)
    }

    fn write_claim(&mut self, key: &str, expected: &[String], claim: Claim) -> Result<String> {
        let fact_key = fact_key(key)?;
        let actual = self.db()?.fact_key_heads(&fact_key, self.name)?;
        if actual.len() != expected.len() || actual.iter().any(|id| !expected.contains(id)) {
            return Err(Error::Conflict { actual });
        }
        let Claim {
            text,
            author,
            premises,
            assessment,
        } = claim;
        if author.trim().is_empty() || premises.is_empty() {
            return Err(Error::Invalid("a claim needs an author and evidence"));
        }
        if let Assessment::Assessed {
            basis, rationale, ..
        } = &assessment
            && (basis.is_empty() || rationale.trim().is_empty())
        {
            return Err(Error::Invalid("an assessment needs grounds and rationale"));
        }
        let mut edges = Vec::new();
        let corroboration = matches!(&assessment, Assessment::Assessed {basis, ..}
            if basis.contains(&Basis::IndependentCorroboration));
        let mut origins = BTreeSet::new();
        for id in premises.into_iter().collect::<BTreeSet<_>>() {
            let (_, source, _) = self.read(&id)?;
            // Distinct origins are necessary for corroboration. The author
            // still has to justify that they are independent.
            if corroboration && origins.len() < 2 {
                match source {
                    Metadata::Observation { origin, .. } => {
                        origins.insert(origin);
                    }
                    Metadata::Claim { .. } => origins.extend(self.explain(&id)?.origins),
                }
            }
            edges.push(edge(&id, LinkType::DerivedFrom));
        }
        if corroboration && origins.len() < 2 {
            return Err(Error::Invalid("corroboration requires distinct origins"));
        }
        edges.extend(actual.iter().map(|id| edge(id, LinkType::Supersedes)));
        self.insert(
            &text,
            Metadata::Claim {
                fact_key,
                author,
                assessment,
            },
            &edges,
        )
    }

    /// Return the requested version, never substituting a later revision.
    pub fn get(&self, id: &str) -> Result<Record> {
        let (text, metadata, recorded_at) = self.read(id)?;
        match metadata {
            Metadata::Observation {
                origin,
                reported_by,
                occurred_at,
            } => Ok(Record::Observation {
                id: id.into(),
                recorded_at,
                report: Observation {
                    text,
                    origin,
                    reported_by,
                    occurred_at,
                },
                corrects: self.links(id, LinkDirection::Outbound, corrects())?,
                corrected_by: self.links(id, LinkDirection::Inbound, corrects())?,
                contradicts: self.links(id, LinkDirection::Both, LinkType::Contradicts)?,
                related_to: self.links(id, LinkDirection::Outbound, related_to())?,
                related_from: self.links(id, LinkDirection::Inbound, related_to())?,
            }),
            Metadata::Claim {
                fact_key,
                author,
                assessment,
            } => Ok(Record::Claim {
                id: id.into(),
                recorded_at,
                current: self
                    .db()?
                    .fact_key_heads(&fact_key, self.name)?
                    .iter()
                    .any(|head| head == id),
                key: fact_key,
                claim: Claim {
                    text,
                    author,
                    assessment,
                    premises: self.links(id, LinkDirection::Outbound, LinkType::DerivedFrom)?,
                },
                supersedes: self.links(id, LinkDirection::Outbound, LinkType::Supersedes)?,
                superseded_by: self.links(id, LinkDirection::Inbound, LinkType::Supersedes)?,
                contradicts: self.links(id, LinkDirection::Both, LinkType::Contradicts)?,
            }),
        }
    }

    /// List current keys in lexical order. The cursor is an exclusive lower bound.
    pub fn discover(&self, prefix: &str, after: Option<&str>, limit: usize) -> Result<KeyPage> {
        if !(1..=100).contains(&limit) {
            return Err(Error::Invalid("limit must be between 1 and 100"));
        }
        let prefix = prefix.trim().to_ascii_lowercase();
        let after = after.unwrap_or_default().trim().to_ascii_lowercase();
        // Match fact_key_heads before applying the page limit. Release the
        // connection before resolving the page through the same store owner.
        let mut names = {
            let conn = self.db()?.conn();
            let mut stmt = conn
                .prepare_cached(
                    "SELECT DISTINCT m.fact_key FROM memories m
                     WHERE m.namespace = ?1 AND m.fact_key > ?2
                       AND instr(m.fact_key, ?3) = 1 AND m.consolidation_status = 'active'
                       AND NOT EXISTS (
                         SELECT 1 FROM record_links l WHERE l.target_rid = m.rid
                           AND l.link_type = 'supersedes' AND l.status = 'active'
                           AND l.selection_state = 'selected')
                     ORDER BY m.fact_key LIMIT ?4",
                )
                .map_err(yantrikdb::YantrikDbError::from)?;
            stmt.query_map((self.name, after, prefix, limit + 1), |r| {
                r.get::<_, String>(0)
            })
            .map_err(yantrikdb::YantrikDbError::from)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(yantrikdb::YantrikDbError::from)?
        };
        let next_after = (names.len() > limit).then(|| names[limit - 1].clone());
        names.truncate(limit);
        let mut keys = Vec::with_capacity(names.len());
        for key in names {
            let heads = self.resolve(&key)?;
            let description = match heads.as_slice() {
                [only] => Some(only.claim.text.trim().chars().take(120).collect()),
                _ => None,
            };
            keys.push(KeySummary {
                key,
                description,
                head_count: heads.len(),
                needs_review: heads.iter().any(|head| head.needs_review),
            });
        }
        Ok(KeyPage {
            namespace: self.name.into(),
            keys,
            next_after,
        })
    }

    pub fn resolve(&self, key: &str) -> Result<Vec<Explanation>> {
        self.db()?
            .fact_key_heads(&fact_key(key)?, self.name)?
            .iter()
            .map(|id| self.explain(id))
            .collect()
    }

    fn links(&self, id: &str, dir: LinkDirection, kind: LinkType) -> Result<Vec<String>> {
        Ok(self
            .db()?
            .linked_records(id, dir, Some(&kind))?
            .into_iter()
            .map(|r| r.rid)
            .collect())
    }

    pub fn history(&self, id: &str) -> Result<Vec<String>> {
        let mut queue = VecDeque::from([id.to_owned()]);
        let mut seen = HashSet::new();
        let mut versions = Vec::new();
        while let Some(node) = queue.pop_front() {
            if !seen.insert(node.clone()) {
                continue;
            }
            if seen.len() > LIMIT {
                return Err(Error::IncompleteTraversal);
            }
            if !matches!(self.read(&node)?.1, Metadata::Claim { .. }) {
                return Err(Error::Invalid("history requires a claim"));
            }
            queue.extend(self.links(&node, LinkDirection::Outbound, LinkType::Supersedes)?);
            versions.push(node);
        }
        Ok(versions)
    }

    // Bound fan-out before loading a whole adjacency list. These lookups
    // are directional, including for the stored edge of a disagreement.
    fn directed_links(
        &self,
        id: &str,
        direction: LinkDirection,
        kind: &LinkType,
        limit: usize,
    ) -> Result<Vec<String>> {
        let sql = match direction {
            LinkDirection::Outbound => {
                "SELECT target_rid FROM record_links WHERE source_rid = ?1
                 AND link_type = ?2 AND status = 'active' AND selection_state = 'selected'
                 ORDER BY created_at, target_rid LIMIT ?3"
            }
            LinkDirection::Inbound => {
                "SELECT source_rid FROM record_links WHERE target_rid = ?1
                 AND link_type = ?2 AND status = 'active' AND selection_state = 'selected'
                 ORDER BY created_at, source_rid LIMIT ?3"
            }
            LinkDirection::Both => unreachable!("directional lookup"),
        };
        let conn = self.db()?.conn();
        let mut stmt = conn
            .prepare_cached(sql)
            .map_err(yantrikdb::YantrikDbError::from)?;
        let ids = stmt
            .query_map((id, kind.as_str(), limit + 1), |r| r.get(0))
            .map_err(yantrikdb::YantrikDbError::from)?
            .collect::<std::result::Result<Vec<String>, _>>()
            .map_err(yantrikdb::YantrikDbError::from)?;
        if ids.len() > limit {
            return Err(Error::IncompleteTraversal);
        }
        Ok(ids)
    }

    pub fn explain(&self, id: &str) -> Result<Explanation> {
        self.explain_with_limit(id, LIMIT)
    }

    // A challenge ends a review path. It supplies no evidence for the claim.
    fn append_disputes(
        &self,
        path: &[String],
        reasons: &mut Vec<ReviewReason>,
        limit: usize,
    ) -> Result<()> {
        let id = path.last().expect("a claim path includes its root");
        for report in self.directed_links(
            id,
            LinkDirection::Inbound,
            &LinkType::Contradicts,
            limit - reasons.len(),
        )? {
            if !matches!(self.read(&report)?.1, Metadata::Observation { .. }) {
                return Err(Error::Invalid("only observations can dispute a claim"));
            }
            let mut witness = path.to_vec();
            witness.push(report);
            reasons.push(ReviewReason {
                change: Change::Contradiction,
                path: witness,
            });
        }
        Ok(())
    }

    fn explain_with_limit(&self, id: &str, limit: usize) -> Result<Explanation> {
        let (
            text,
            Metadata::Claim {
                author, assessment, ..
            },
            _,
        ) = self.read(id)?
        else {
            return Err(Error::Invalid(
                "explain requires a claim. Use get for observations",
            ));
        };
        let premises =
            self.directed_links(id, LinkDirection::Outbound, &LinkType::DerivedFrom, limit)?;
        let mut origins = BTreeSet::new();
        let mut reasons = Vec::new();
        let mut queue = VecDeque::new();
        let mut seen = HashSet::from([id.to_owned()]);
        if premises.len() >= limit {
            return Err(Error::IncompleteTraversal);
        }
        self.append_disputes(&[id.to_owned()], &mut reasons, limit)?;
        // Retain one shortest witness per changed premise in a shared graph.
        for premise in &premises {
            seen.insert(premise.clone());
            queue.push_back((premise.clone(), vec![id.to_owned()]));
        }
        while let Some((node, mut path)) = queue.pop_front() {
            path.push(node.clone());
            let relation = match self.read(&node)?.1 {
                Metadata::Observation { origin, .. } => {
                    origins.insert(origin);
                    corrects()
                }
                Metadata::Claim { .. } => {
                    self.append_disputes(&path, &mut reasons, limit)?;
                    for parent in self.directed_links(
                        &node,
                        LinkDirection::Outbound,
                        &LinkType::DerivedFrom,
                        limit,
                    )? {
                        if seen.insert(parent.clone()) {
                            if seen.len() > limit {
                                return Err(Error::IncompleteTraversal);
                            }
                            queue.push_back((parent, path.clone()));
                        }
                    }
                    LinkType::Supersedes
                }
            };
            for changed in self.directed_links(
                &node,
                LinkDirection::Inbound,
                &relation,
                limit - reasons.len(),
            )? {
                let mut witness = path.clone();
                witness.push(changed);
                let change = if relation == LinkType::Supersedes {
                    Change::Revision
                } else {
                    Change::Correction
                };
                reasons.push(ReviewReason {
                    change,
                    path: witness,
                });
            }
        }
        Ok(Explanation {
            id: id.into(),
            claim: Claim {
                text,
                author,
                premises,
                assessment,
            },
            origins: origins.into_iter().collect(),
            needs_review: !reasons.is_empty(),
            reasons,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedding::Hashed;

    #[test]
    fn a_duplicate_descriptor_cannot_extend_store_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Store::open(dir.path(), Hashed);
        let owner = open().unwrap();
        // Model the descriptor inherited between fork and exec without a timing race.
        let inherited = owner._lock.file.try_clone().unwrap();
        assert!(matches!(open(), Err(Error::Busy)));
        drop(owner);
        let next = open().unwrap();
        drop(inherited);
        assert!(matches!(open(), Err(Error::Busy)));
        drop(next);
    }
}
