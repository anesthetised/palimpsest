use super::{Metadata, Namespace, Result, corrects};
use crate::{Error, Explanation, Observation};
use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use yantrikdb::{LinkDirection, LinkType};

const MAX_ITEMS: usize = 64;
const MAX_EDGES: usize = 512;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct EvidenceContext {
    pub namespace: String,
    pub ids: Vec<String>,
    pub items: Vec<EvidenceItem>,
    /// Completeness of this graph walk, never a judgment about an answer.
    pub complete: bool,
    pub traversal_limited: bool,
    /// Number of whole records skipped during packing.
    pub over_budget: usize,
    /// A bounded sample of skipped or unexpanded IDs.
    pub omitted_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceItem {
    Observation {
        id: String,
        recorded_at: f64,
        report: Observation,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        corrects: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        corrected_by: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        contradicts: Vec<String>,
    },
    Claim {
        key: String,
        recorded_at: f64,
        current: bool,
        #[serde(flatten)]
        explanation: Explanation,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        supersedes: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        superseded_by: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        contradicts: Vec<String>,
    },
}

impl EvidenceItem {
    fn neighbors(&self) -> impl Iterator<Item = &String> {
        let groups: [&[String]; 4] = match self {
            Self::Observation {
                corrects,
                corrected_by,
                contradicts,
                ..
            } => [corrected_by, corrects, contradicts, &[]],
            Self::Claim {
                explanation,
                supersedes,
                superseded_by,
                contradicts,
                ..
            } => [
                superseded_by,
                contradicts,
                &explanation.claim.premises,
                supersedes,
            ],
        };
        groups.into_iter().flatten()
    }
}

fn size(value: &impl Serialize) -> Result<usize> {
    Ok(serde_json::to_vec(value).map_err(Error::Metadata)?.len())
}

// The CLI and MCP client decode the owner's JSON before encoding it again.
// A float timestamp can gain a digit in that round trip.
fn result_size(out: &EvidenceContext) -> Result<usize> {
    let bytes = serde_json::to_vec(out).map_err(Error::Metadata)?;
    let received: serde_json::Value = serde_json::from_slice(&bytes).map_err(Error::Metadata)?;
    Ok(bytes.len().max(size(&received)?))
}

impl Namespace<'_> {
    /// Return exact records once, retaining typed links even to omitted items.
    pub fn context(&self, ids: &[String], max_bytes: usize) -> Result<EvidenceContext> {
        if !(1..=20).contains(&ids.len()) || !(1..=MAX_BYTES).contains(&max_bytes) {
            return Err(Error::Invalid("expected 1 to 20 IDs and 1 to 262144 bytes"));
        }
        // Every root is read before any neighbor, even if the byte limit is hit.
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        for id in ids {
            if seen.insert(id.clone()) {
                queue.push_back(id.clone());
            }
        }
        let mut out = EvidenceContext {
            namespace: self.name.into(),
            ids: queue.iter().cloned().collect(),
            items: Vec::new(),
            complete: true,
            traversal_limited: false,
            over_budget: 0,
            omitted_ids: Vec::new(),
        };
        let mut omitted = Vec::new();
        let mut edges = MAX_EDGES;
        let mut used = size(&out)?;
        for _ in 0..MAX_ITEMS {
            let Some(id) = queue.pop_front() else { break };
            let item = match self.evidence_item(&id, &mut edges) {
                Ok(item) => item,
                Err(Error::IncompleteTraversal) => {
                    out.traversal_limited = true;
                    omitted.push(id);
                    continue;
                }
                Err(e) => return Err(e),
            };
            for next in item.neighbors() {
                if seen.insert(next.clone()) {
                    queue.push_back(next.clone());
                }
            }
            // Follow links even when a large source itself cannot fit.
            let cost = size(&item)? + usize::from(!out.items.is_empty());
            if used + cost <= max_bytes {
                used += cost;
                out.items.push(item);
            } else {
                out.over_budget += 1;
                omitted.push(id);
            }
        }
        out.traversal_limited |= !queue.is_empty();
        out.complete = omitted.is_empty() && !out.traversal_limited;
        omitted.extend(queue);
        // A false flag or two-digit count can grow the envelope. Remove
        // whole items before spending any remaining space on omission IDs.
        let mut used = loop {
            let actual = result_size(&out)?;
            if actual <= max_bytes {
                break actual;
            }
            let Some(item) = out.items.pop() else {
                return Err(Error::Invalid("max_bytes cannot fit context metadata"));
            };
            omitted.push(match item {
                EvidenceItem::Claim { explanation, .. } => explanation.id,
                EvidenceItem::Observation { id, .. } => id,
            });
            out.complete = false;
            out.over_budget += 1;
        };
        for id in omitted.into_iter().take(20) {
            used += size(&id)? + usize::from(!out.omitted_ids.is_empty());
            if used > max_bytes {
                break;
            }
            out.omitted_ids.push(id);
        }
        Ok(out)
    }

    fn evidence_item(&self, id: &str, remaining: &mut usize) -> Result<EvidenceItem> {
        let (text, metadata, recorded_at) = self.read(id)?;
        let mut links = |direction, kind| {
            let ids = self.directed_links(id, direction, &kind, *remaining)?;
            *remaining -= ids.len();
            Ok::<_, Error>(ids)
        };
        use LinkDirection::{Inbound, Outbound};
        let mut contradicts = links(Inbound, LinkType::Contradicts)?;
        contradicts.extend(links(Outbound, LinkType::Contradicts)?);
        Ok(match metadata {
            Metadata::Observation {
                origin,
                reported_by,
                occurred_at,
            } => EvidenceItem::Observation {
                id: id.into(),
                recorded_at,
                report: Observation {
                    text,
                    origin,
                    reported_by,
                    occurred_at,
                },
                corrects: links(Outbound, corrects())?,
                corrected_by: links(Inbound, corrects())?,
                contradicts,
            },
            Metadata::Claim { fact_key, .. } => {
                let supersedes = links(Outbound, LinkType::Supersedes)?;
                let superseded_by = links(Inbound, LinkType::Supersedes)?;
                let explanation = self.explain_with_limit(id, MAX_ITEMS)?;
                *remaining = remaining
                    .checked_sub(explanation.claim.premises.len())
                    .ok_or(Error::IncompleteTraversal)?;
                EvidenceItem::Claim {
                    current: self
                        .db()?
                        .fact_key_heads(&fact_key, self.name)?
                        .iter()
                        .any(|head| head == id),
                    key: fact_key,
                    recorded_at,
                    explanation,
                    supersedes,
                    superseded_by,
                    contradicts,
                }
            }
        })
    }
}
