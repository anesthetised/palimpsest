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
    ByOrigin,
    ExactCopy,
    WithDisputes,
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

impl Item {
    fn size(&self) -> Result<usize, Error> {
        // Newline-delimited JSON, including the final newline.
        Ok(serde_json::to_vec(self).map_err(Error::Metadata)?.len() + 1)
    }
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
    // use of the same slots as ordinary hits. Visit each ID once in this pass.
    fn add(
        &mut self,
        ns: &Namespace<'_>,
        id: String,
        hops: usize,
        strategy: Strategy,
        budget: usize,
    ) -> Result<(), Error> {
        if self.items.len() == K || !self.seen.insert(id.clone()) {
            return Ok(());
        }
        let (text, needs_review, links, disputes) = match self.read(ns, &id)? {
            Record::Observation {
                report,
                corrected_by,
                contradicts,
                ..
            } => (
                report.text,
                !corrected_by.is_empty(),
                corrected_by,
                contradicts,
            ),
            Record::Claim { claim, current, .. } => {
                let stale = !current || ns.explain(&id)?.needs_review;
                (claim.text, stale, claim.premises, Vec::new())
            }
        };
        if hops > 0 {
            for target in links {
                self.add(ns, target, hops - 1, strategy, budget)?;
            }
        }
        let filter = !matches!(
            strategy,
            Strategy::Lexical | Strategy::Vector | Strategy::Hybrid
        );
        if self.items.len() == K || (filter && needs_review) {
            return Ok(());
        }
        let item = Item {
            id,
            text,
            needs_review,
        };
        let size = item.size()?;
        if self.bytes + size <= budget {
            self.bytes += size;
            self.items.push(item);
            if hops > 0 && matches!(strategy, Strategy::WithDisputes) {
                for other in disputes {
                    self.add(ns, other, hops - 1, strategy, budget)?;
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, ns: &Namespace<'_>, id: &str) -> Result<Record, Error> {
        self.reads += 1;
        ns.get(id)
    }

    // Consider one swap within the evidence of a matching claim. Neither
    // the scoring labels nor the expected number of facts are available here.
    fn replace_repeat(
        &mut self,
        ns: &Namespace<'_>,
        ranked: &[String],
        budget: usize,
        strategy: Strategy,
    ) -> Result<(), Error> {
        let mut origins = HashSet::new();
        let mut seen = HashSet::new();
        let mut repeat = None;
        for i in 0..self.items.len() {
            let id = self.items[i].id.clone();
            let Record::Observation {
                report,
                corrected_by,
                contradicts,
                corrects,
                ..
            } = self.read(ns, &id)?
            else {
                continue;
            };
            origins.insert(report.origin.clone());
            if !corrected_by.is_empty() || !contradicts.is_empty() || !corrects.is_empty() {
                continue;
            }
            let detail = (!matches!(strategy, Strategy::ByOrigin)).then_some((
                report.text,
                report.reported_by,
                report.occurred_at,
            ));
            if !seen.insert((report.origin.clone(), detail)) && repeat.is_none() {
                repeat = Some((i, report.origin));
            }
        }
        let Some((slot, origin)) = repeat else {
            return Ok(());
        };
        let retained = self.bytes - self.items[slot].size()?;
        for id in ranked {
            let Record::Claim {
                claim,
                current: true,
                ..
            } = self.read(ns, id)?
            else {
                continue;
            };
            if ns.explain(id)?.needs_review {
                continue;
            }
            let mut shared = false;
            let mut replacement = None;
            for premise in claim.premises {
                let Record::Observation {
                    report,
                    corrected_by,
                    contradicts,
                    ..
                } = self.read(ns, &premise)?
                else {
                    continue;
                };
                if !corrected_by.is_empty() || !contradicts.is_empty() {
                    continue;
                }
                shared |= report.origin == origin;
                if origins.contains(&report.origin) || replacement.is_some() {
                    continue;
                }
                let candidate = Item {
                    id: premise,
                    text: report.text,
                    needs_review: false,
                };
                let size = retained + candidate.size()?;
                if size <= budget {
                    replacement = Some((candidate, size));
                }
            }
            if shared && let Some((item, size)) = replacement {
                self.items[slot] = item;
                self.bytes = size;
                break;
            }
        }
        Ok(())
    }
}

pub fn retrieve(ns: &mut Namespace<'_>, query: &str, strategy: Strategy) -> Result<Context, Error> {
    pack(ns, query, strategy, BYTES)
}

pub fn pack(
    ns: &mut Namespace<'_>,
    query: &str,
    strategy: Strategy,
    budget: usize,
) -> Result<Context, Error> {
    let ranked = match strategy {
        Strategy::Lexical
        | Strategy::LexicalGraph
        | Strategy::ByOrigin
        | Strategy::ExactCopy
        | Strategy::WithDisputes => search(ns, query, RecallMode::Lexical)?,
        Strategy::Vector => search(ns, query, RecallMode::Semantic)?,
        Strategy::Hybrid | Strategy::Filtered | Strategy::Graph => fuse([
            search(ns, query, RecallMode::Lexical)?,
            search(ns, query, RecallMode::Semantic)?,
        ]),
    };
    let mut ctx = Context::default();
    let swap = matches!(
        strategy,
        Strategy::ByOrigin | Strategy::ExactCopy | Strategy::WithDisputes
    );
    let traverse = swap || matches!(strategy, Strategy::Graph | Strategy::LexicalGraph);
    for id in &ranked {
        ctx.add(
            ns,
            id.clone(),
            if traverse { 2 } else { 0 },
            strategy,
            budget,
        )?;
        if ctx.items.len() == K {
            break;
        }
    }
    if swap && ctx.items.len() > 1 {
        ctx.replace_repeat(ns, &ranked, budget, strategy)?;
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
        filtered
            .add(&ns, claim.clone(), 0, Strategy::Filtered, BYTES)
            .unwrap();
        assert!(filtered.items.is_empty());
        let mut graph = Context::default();
        graph
            .add(&ns, claim.clone(), 2, Strategy::Graph, BYTES)
            .unwrap();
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
