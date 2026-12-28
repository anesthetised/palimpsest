//! Reference histories use operation numbers throughout, independent of store IDs.
use std::collections::{BTreeMap, BTreeSet};

pub type Node = usize;

#[derive(Debug)]
pub enum Step {
    Report(&'static str),
    Correct(&'static str, Node),
    Dispute(&'static str, Node),
    Claim {
        key: &'static str,
        premises: Vec<Node>,
        expected: Vec<Node>,
    },
}

use Step::*;

pub fn history(seed: u8) -> Vec<Step> {
    let mut trace = Vec::new();
    let mut add = |step| {
        trace.push(step);
        trace.len() - 1
    };
    let derive = |key, premises| Claim {
        key,
        premises,
        expected: vec![],
    };
    let report = add(Report("dispatch"));
    let copy = add(Report("dispatch"));
    let other = add(Report("audit"));
    let base = add(derive("base", vec![report]));
    let left = add(derive("left", vec![base, copy]));
    let right = add(derive(
        "right",
        if seed & 1 == 0 {
            vec![base]
        } else {
            vec![base, other]
        },
    ));
    let mut join = vec![left, right];
    if seed & 2 != 0 {
        join.push(base);
    }
    add(derive("join", join));
    add(derive("independent", vec![copy, other]));

    let fix = add(Correct("amendment", report));
    let mut revised = vec![fix];
    if seed & 4 != 0 {
        revised.push(base);
    }
    let next = add(Claim {
        key: "base",
        premises: revised,
        expected: vec![base],
    });
    let objection = add(Dispute("challenger", base));
    let last = add(Correct("erratum", fix));
    add(Correct("clarification", objection));
    // Both an obsolete head and a superset containing the current head must fail.
    for expected in [vec![base], vec![base, next]] {
        add(Claim {
            key: "base",
            premises: vec![last],
            expected,
        });
    }
    add(Claim {
        key: "left",
        premises: vec![next, last],
        expected: vec![left],
    });
    trace
}

#[derive(Default)]
pub struct Graph {
    pub records: BTreeMap<Node, Step>,
    pub heads: BTreeMap<&'static str, Node>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reason {
    Corrected,
    Revised,
    Disputed,
}

#[derive(Default)]
pub struct Proof {
    pub origins: BTreeSet<&'static str>,
    pub reasons: Vec<(Reason, Node, Node)>,
    pub paths: BTreeMap<Node, Vec<Vec<Node>>>,
}

impl Graph {
    // These histories start empty and serialize successful writes, so a key
    // has at most one head. A conflict leaves the entire graph unchanged.
    pub fn apply(&mut self, n: Node, step: Step) -> Result<(), Vec<Node>> {
        if let Claim { key, expected, .. } = &step {
            let actual: Vec<_> = self.heads.get(key).copied().into_iter().collect();
            if *expected != actual {
                return Err(actual);
            }
            self.heads.insert(key, n);
        }
        self.records.insert(n, step);
        Ok(())
    }

    pub fn proof(&self, root: Node) -> Proof {
        // Enumerate every route in the tiny DAG, including both arms of a diamond.
        // Changes are matched only after the premise paths have been enumerated.
        let mut proof = Proof::default();
        self.visit(vec![root], &mut proof);
        for (&n, step) in &self.records {
            let (kind, target) = match step {
                Correct(_, source) => (Reason::Corrected, *source),
                Dispute(_, source) => (Reason::Disputed, *source),
                Claim { expected, .. } if !expected.is_empty() && expected[0] != root => {
                    (Reason::Revised, expected[0])
                }
                _ => continue,
            };
            if proof.paths.contains_key(&target) {
                proof.reasons.push((kind, target, n));
            }
        }
        proof
    }

    fn visit(&self, path: Vec<Node>, proof: &mut Proof) {
        let n = *path.last().unwrap();
        match &self.records[&n] {
            Report(origin) | Correct(origin, _) | Dispute(origin, _) => {
                proof.origins.insert(origin);
            }
            Claim { premises, .. } => {
                for &parent in premises {
                    let mut branch = path.clone();
                    branch.push(parent);
                    self.visit(branch, proof);
                }
            }
        }
        proof.paths.entry(n).or_default().push(path);
    }
}
