//! Retrieval only. No fixture names, relevance labels or split selection.
use palimpsest::{Error, Namespace, RecallHit, RecallMode, Record};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub const K: usize = 3;
pub const BYTES: usize = 384;
const DEPTH: usize = 10;
const RRF: f64 = 60.0;

#[derive(Clone, Copy, Debug)]
pub enum Strategy {
    Lexical,
    Vector,
    Hybrid,
    Filtered,
    LexicalGraph,
    Graph,
}

fn search(ns: &mut Namespace<'_>, query: &str, mode: RecallMode) -> Result<Vec<String>, Error> {
    let mut ids = Vec::new();
    for hit in ns.recall(query, DEPTH, Some(mode))?.hits {
        match hit {
            RecallHit::Observation { id, .. } => ids.push(id),
            RecallHit::Claim { versions, .. } => ids.extend(versions.into_iter().map(|v| v.id)),
        }
    }
    Ok(ids)
}

fn fuse(lists: [Vec<String>; 2]) -> Vec<String> {
    let mut scores = BTreeMap::new();
    for (lane, list) in lists.into_iter().enumerate() {
        for (index, id) in list.into_iter().enumerate() {
            let (score, _) = scores.entry(id).or_insert((0.0, (lane, index)));
            *score += 1.0 / (RRF + (index + 1) as f64);
        }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    // Ties follow first appearance, independent of generated record IDs.
    ranked.sort_by(|(_, (a, first)), (_, (b, next))| b.total_cmp(a).then(first.cmp(next)));
    ranked.into_iter().map(|(id, _)| id).collect()
}

#[derive(Serialize)]
pub struct Item {
    pub id: String,
    pub text: String,
    pub needs_review: bool,
}

#[derive(Default)]
pub struct Context {
    pub items: Vec<Item>,
    pub bytes: usize,
    pub reads: usize,
    seen: HashSet<String>,
}

impl Context {
    // At most two hops per candidate. Evidence and corrections get first
    // use of the same slots as ordinary hits. Inspect each ID at most once.
    fn add(
        &mut self,
        ns: &Namespace<'_>,
        id: String,
        hops: usize,
        filter: bool,
    ) -> Result<(), Error> {
        if self.items.len() == K || !self.seen.insert(id.clone()) {
            return Ok(());
        }
        self.reads += 1;
        let (text, needs_review, links) = match ns.get(&id)? {
            Record::Observation {
                report,
                corrected_by,
                ..
            } => (report.text, !corrected_by.is_empty(), corrected_by),
            Record::Claim { claim, current, .. } => {
                let stale = !current || ns.explain(&id)?.needs_review;
                (claim.text, stale, claim.premises)
            }
        };
        if hops > 0 {
            for target in links {
                self.add(ns, target, hops - 1, filter)?;
            }
        }
        if self.items.len() == K || (filter && needs_review) {
            return Ok(());
        }
        let item = Item {
            id,
            text,
            needs_review,
        };
        // Context is newline-delimited JSON, including the final newline.
        let size = serde_json::to_vec(&item).map_err(Error::Metadata)?.len() + 1;
        if self.bytes + size <= BYTES {
            self.bytes += size;
            self.items.push(item);
        }
        Ok(())
    }
}

pub fn retrieve(ns: &mut Namespace<'_>, query: &str, strategy: Strategy) -> Result<Context, Error> {
    let ranked = match strategy {
        Strategy::Lexical | Strategy::LexicalGraph => search(ns, query, RecallMode::Lexical)?,
        Strategy::Vector => search(ns, query, RecallMode::Semantic)?,
        Strategy::Hybrid | Strategy::Filtered | Strategy::Graph => fuse([
            search(ns, query, RecallMode::Lexical)?,
            search(ns, query, RecallMode::Semantic)?,
        ]),
    };
    let mut ctx = Context::default();
    let traverse = matches!(strategy, Strategy::Graph | Strategy::LexicalGraph);
    let filter = traverse || matches!(strategy, Strategy::Filtered);
    for id in ranked {
        ctx.add(ns, id, if traverse { 2 } else { 0 }, filter)?;
        if ctx.items.len() == K {
            break;
        }
    }
    Ok(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn following_an_outdated_claim_reaches_the_correction() {
        use palimpsest::{Store, embedding::Hashed};

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path(), Hashed).unwrap();
        let mut ns = store.namespace("synthetic").unwrap();
        let labels = crate::fixture::seed(&mut ns).unwrap();
        let claim = labels
            .iter()
            .find(|(_, label)| label.name == "dock-plan")
            .unwrap()
            .0;
        let mut filtered = Context::default();
        filtered.add(&ns, claim.clone(), 0, true).unwrap();
        assert!(filtered.items.is_empty());
        let mut graph = Context::default();
        graph.add(&ns, claim.clone(), 2, true).unwrap();
        assert_eq!(graph.items.len(), 1);
        assert_eq!(labels[&graph.items[0].id].name, "dock");
        assert_eq!(graph.reads, 3);
    }

    #[test]
    fn agreement_wins_and_ties_follow_first_appearance() {
        let ranked = fuse([
            vec!["z".to_owned(), "both".to_owned()],
            vec!["a".to_owned(), "both".to_owned()],
        ]);
        assert_eq!(ranked, ["both", "z", "a"]);
    }
}
