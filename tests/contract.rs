//! Offline graph contract. See docs/graph-contract.md for the seed matrix.
#[path = "contract/model.rs"]
mod model;

use model::{Graph, Node, Proof, Reason, Step, Step::*};
use palimpsest::{
    Assessment, CandidateReason, Change, Claim, Error, Explanation, Namespace, Observation,
    RecallHit, Record, Store, embedding::Hashed,
};
use std::collections::{BTreeMap, BTreeSet};

fn report(origin: &str) -> Observation {
    Observation {
        text: format!("Report from {origin}"),
        origin: origin.into(),
        reported_by: "desk".into(),
        occurred_at: None,
    }
}

fn claim(key: &str, premises: Vec<String>) -> Claim {
    Claim {
        text: format!("Summary for {key}"),
        author: "planner".into(),
        premises,
        assessment: Assessment::Unassessed,
    }
}

#[derive(Default)]
struct Run {
    graph: Graph,
    ids: BTreeMap<Node, String>,
}

impl Run {
    fn ids(&self, nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|n| self.ids[n].clone()).collect()
    }

    fn node(&self, id: &str) -> Node {
        self.ids
            .iter()
            .find_map(|(&n, rid)| (rid == id).then_some(n))
            .expect("unknown or foreign record")
    }

    fn replay(ns: &mut Namespace<'_>, seed: u8) -> Self {
        let mut run = Self::default();
        for (n, step) in model::history(seed).into_iter().enumerate() {
            eprintln!("seed {seed}, {n}: {step:?}");
            let actual = match &step {
                Report(origin) => ns.observe(report(origin), None),
                Correct(origin, target) => ns.observe(report(origin), Some(&run.ids[target])),
                Dispute(origin, target) => {
                    ns.observe_with_links(report(origin), None, Some(&run.ids[target]), None)
                }
                Step::Claim {
                    key,
                    premises,
                    expected,
                } => {
                    let claim = claim(key, run.ids(premises));
                    if expected.is_empty() {
                        ns.derive(key, claim)
                    } else {
                        ns.revise(key, &run.ids(expected), claim)
                    }
                }
            };
            match run.graph.apply(n, step) {
                Ok(()) => {
                    let id = actual.unwrap();
                    assert!(!run.ids.values().any(|old| *old == id));
                    run.ids.insert(n, id);
                }
                Err(heads) => {
                    let Err(Error::Conflict { actual }) = actual else {
                        panic!("expected conflict, got {actual:?}");
                    };
                    assert_eq!(actual, run.ids(&heads));
                }
            }
            run.check(ns);
        }
        run
    }

    fn shortest(&self, proof: &Proof, target: Node, path: &[String]) {
        let routes = &proof.paths[&target];
        let path: Vec<_> = path.iter().map(|id| self.node(id)).collect();
        assert!(routes.contains(&path), "{path:?} is not in {routes:?}");
        assert_eq!(Some(path.len()), routes.iter().map(Vec::len).min());
    }

    fn reasons<'a>(&self, proof: &Proof, actual: impl Iterator<Item = (Reason, &'a [String])>) {
        let mut missing: Vec<_> = proof.reasons.iter().collect();
        for (kind, path) in actual {
            let (change, route) = path.split_last().unwrap();
            let target = self.node(route.last().unwrap());
            self.shortest(proof, target, route);
            let reason = (kind, target, self.node(change));
            let pos = missing
                .iter()
                .position(|r| **r == reason)
                .unwrap_or_else(|| panic!("unexpected reason {reason:?}, remaining {missing:?}"));
            missing.swap_remove(pos);
        }
        assert!(missing.is_empty(), "missing reasons {missing:?}");
    }

    fn check_explanation(
        &self,
        n: Node,
        key: &str,
        premises: &[Node],
        mut actual: Explanation,
    ) -> Proof {
        let proof = self.graph.proof(n);
        assert_eq!(actual.id, self.ids[&n]);
        let mut expected = claim(key, self.ids(premises));
        expected.premises.sort();
        actual.claim.premises.sort();
        assert_eq!(serde_json::json!(actual.claim), serde_json::json!(expected));
        actual.origins.sort();
        assert_eq!(
            actual.origins,
            proof.origins.iter().copied().collect::<Vec<_>>()
        );
        assert_eq!(actual.needs_review, !proof.reasons.is_empty());
        self.reasons(
            &proof,
            actual.reasons.iter().map(|reason| {
                let kind = match reason.change {
                    Change::Correction => Reason::Corrected,
                    Change::Revision => Reason::Revised,
                    Change::Contradiction => Reason::Disputed,
                };
                (kind, reason.path.as_slice())
            }),
        );
        proof
    }

    fn check(&self, ns: &Namespace<'_>) {
        let mut proofs = BTreeMap::new();
        let review = ns.review(None, None, 50).unwrap();
        assert!(review.incomplete_ids.is_empty() && review.next_after.is_none());
        let mut candidates = review.candidates;
        let mut candidate = |id: &str| {
            let index = candidates
                .iter()
                .position(|c| c.id == id)
                .unwrap_or_else(|| panic!("missing review candidate {}", self.node(id)));
            candidates.swap_remove(index)
        };
        let mut visible = BTreeSet::new();
        for (&n, step) in &self.graph.records {
            let id = &self.ids[&n];
            let Step::Claim {
                key,
                premises,
                expected,
            } = step
            else {
                visible.insert(n);
                if let Dispute(_, target) = step {
                    let item = candidate(id);
                    assert!(matches!(item.reasons.as_slice(),
                        [CandidateReason::Contradiction { other_id }] if other_id == &self.ids[target]));
                }
                continue;
            };
            let current = self.graph.heads[key] == n;
            let Record::Claim {
                current: flag,
                supersedes,
                ..
            } = ns.get(id).unwrap()
            else {
                panic!("expected claim {n}");
            };
            assert_eq!(current, flag);
            assert_eq!(supersedes, self.ids(expected));
            let explanation = if current {
                visible.insert(n);
                let mut heads = ns.resolve(key).unwrap();
                assert_eq!(heads.len(), 1);
                heads.pop().unwrap()
            } else {
                ns.explain(id).unwrap()
            };
            let proof = self.check_explanation(n, key, premises, explanation);
            if current && !proof.reasons.is_empty() {
                let item = candidate(id);
                assert_eq!(item.origin_count, proof.origins.len());
                self.reasons(
                    &proof,
                    item.reasons.iter().map(|reason| match reason {
                        CandidateReason::CorrectedPremise { path } => {
                            (Reason::Corrected, path.as_slice())
                        }
                        CandidateReason::RevisedPremise { path } => {
                            (Reason::Revised, path.as_slice())
                        }
                        CandidateReason::DisputedClaim { path } => {
                            (Reason::Disputed, path.as_slice())
                        }
                        _ => panic!("unexpected review reason {reason:?}"),
                    }),
                );
            }
            proofs.insert(n, proof);
        }
        assert!(
            candidates.is_empty(),
            "unexpected candidates {candidates:?}"
        );
        let page = ns.timeline(None, None, None, 20).unwrap();
        assert!(page.next_after.is_none());
        for entry in page.hits {
            let id = match entry.hit {
                RecallHit::Observation { id, .. } => id,
                RecallHit::Claim { matched_id, .. } => matched_id,
            };
            assert!(visible.remove(&self.node(&id)));
        }
        assert!(visible.is_empty(), "missing timeline records {visible:?}");
        self.check_impact(ns, &proofs);
    }

    fn check_impact(&self, ns: &Namespace<'_>, proofs: &BTreeMap<Node, Proof>) {
        for (&target, id) in &self.ids {
            let impact = ns.impact(id).unwrap();
            assert!(impact.complete);
            let mut expected: BTreeMap<_, _> = self
                .graph
                .heads
                .iter()
                .filter(|&(_, &n)| n != target && proofs[&n].paths.contains_key(&target))
                .map(|(&key, &n)| (n, key))
                .collect();
            for dependent in impact.dependents {
                let n = self.node(&dependent.id);
                assert_eq!(expected.remove(&n), Some(dependent.key.as_str()));
                self.shortest(&proofs[&n], target, &dependent.path);
            }
            assert!(
                expected.is_empty(),
                "missing dependents {expected:?} for {target}"
            );
        }
    }
}

fn check_pair(north: u8, south: u8) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let a = Run::replay(&mut store.namespace("north").unwrap(), north);
    let b = Run::replay(&mut store.namespace("south").unwrap(), south);
    drop(store);
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    for (name, run, foreign) in [("north", &a, &b), ("south", &b, &a)] {
        eprintln!("reopened {name}, seed pair {north}/{south}");
        let ns = store.namespace(name).unwrap();
        assert!(matches!(
            ns.impact(&foreign.ids[&0]),
            Err(Error::Invalid(_))
        ));
        run.check(&ns);
    }
}

#[test]
fn seeds_0_and_7() {
    check_pair(0, 7);
}

#[test]
fn seeds_1_and_6() {
    check_pair(1, 6);
}

#[test]
fn seeds_2_and_5() {
    check_pair(2, 5);
}

#[test]
fn seeds_3_and_4() {
    check_pair(3, 4);
}

#[test]
fn a_partial_context_cannot_certify_a_clean_proof() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("boundary").unwrap();
    let sources: Vec<_> = (0..64)
        .map(|n| ns.observe(report(&format!("log-{n}")), None).unwrap())
        .collect();
    let fits = ns
        .derive("fits", claim("fits", sources[..63].to_vec()))
        .unwrap();
    let full = ns.context(&[fits], 262144).unwrap();
    assert!(full.complete);
    assert_eq!(full.items.len(), 64);

    ns.observe(report("correction"), Some(&sources[63]))
        .unwrap();
    let root = [ns.derive("large", claim("large", sources)).unwrap()];
    assert!(ns.explain(&root[0]).unwrap().needs_review);
    let mut partial = ns.context(&root, 262144).unwrap();
    assert!(!partial.complete && partial.traversal_limited);
    assert!(partial.items.is_empty());
    assert_eq!(partial.omitted_ids, root);

    // At the last byte that fits only the metadata, even the omitted ID
    // disappears. The incomplete signal must survive.
    partial.omitted_ids.clear();
    let metadata = serde_json::to_vec(&partial).unwrap();
    let exact = ns.context(&root, metadata.len()).unwrap();
    assert_eq!(serde_json::to_vec(&exact).unwrap(), metadata);
    assert!(matches!(
        ns.context(&root, metadata.len() - 1),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn impact_at_the_public_path_budget_retains_only_confirmed_witnesses() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("boundary").unwrap();
    let mut chain = vec![ns.observe(report("root"), None).unwrap()];
    for i in 1..=126 {
        let key = format!("step-{i}");
        chain.push(
            ns.derive(&key, claim(&key, vec![chain[i - 1].clone()]))
                .unwrap(),
        );
    }
    // The chain costs 2 + ... + 127 = 8,127 returned IDs. Add a path of 65.
    ns.derive("branch", claim("branch", vec![chain[63].clone()]))
        .unwrap();
    let full = ns.impact(&chain[0]).unwrap();
    assert!(full.complete);
    assert_eq!(full.dependents.len(), 127);
    assert_eq!(
        full.dependents.iter().map(|d| d.path.len()).sum::<usize>(),
        8192
    );
    ns.derive("last", claim("last", vec![chain[126].clone()]))
        .unwrap();
    let partial = ns.impact(&chain[0]).unwrap();
    assert!(!partial.complete);
    assert_eq!(
        serde_json::json!(partial.dependents),
        serde_json::json!(full.dependents)
    );
}
