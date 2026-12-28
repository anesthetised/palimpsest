use super::{LIMIT, Metadata, Namespace, Result};
use crate::Error;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use yantrikdb::{LinkDirection, LinkType};

#[derive(Debug, Serialize)]
pub struct Impact {
    pub namespace: String,
    pub premise_id: String,
    pub dependents: Vec<Dependent>,
    /// False when a traversal or output limit prevented a full answer.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
pub struct Dependent {
    pub id: String,
    pub key: String,
    /// One shortest path from this current version to the requested premise.
    pub path: Vec<String>,
}

impl Namespace<'_> {
    /// Find current claims that cite an exact record, directly or transitively.
    pub fn impact(&self, id: &str) -> Result<Impact> {
        self.impact_with_limits(id, LIMIT, 4096, 8192)
    }

    fn impact_with_limits(
        &self,
        id: &str,
        nodes: usize,
        mut edges: usize,
        mut path_ids: usize,
    ) -> Result<Impact> {
        self.read(id)?;
        let mut result = Impact {
            namespace: self.name.into(),
            premise_id: id.into(),
            dependents: Vec::new(),
            complete: false,
        };

        // First discovery in reverse BFS gives a shortest path in evidence order.
        let mut parent = HashMap::from([(id.to_owned(), None)]);
        let mut queue = VecDeque::from([id.to_owned()]);
        while let Some(premise) = queue.pop_front() {
            let incoming = match self.directed_links(
                &premise,
                LinkDirection::Inbound,
                &LinkType::DerivedFrom,
                edges,
            ) {
                Ok(ids) => ids,
                Err(Error::IncompleteTraversal) => return Ok(result),
                Err(err) => return Err(err),
            };
            edges -= incoming.len();
            for source in incoming {
                if parent.contains_key(&source) {
                    continue;
                }
                if parent.len() >= nodes {
                    return Ok(result);
                }
                // Link rows have no namespace. Validate each source before following it.
                let Metadata::Claim { fact_key, .. } = self.read(&source)?.1 else {
                    return Err(Error::Invalid("invalid premise link"));
                };
                parent.insert(source.clone(), Some(premise.clone()));
                queue.push_back(source.clone());

                // Historical versions can still be premises of current claims.
                if !self
                    .db()?
                    .fact_key_heads(&fact_key, self.name)?
                    .contains(&source)
                {
                    continue;
                }
                let path: Vec<_> =
                    std::iter::successors(Some(&source), |&node| parent[node].as_ref())
                        .cloned()
                        .collect();
                let Some(remaining) = path_ids.checked_sub(path.len()) else {
                    return Ok(result);
                };
                path_ids = remaining;
                result.dependents.push(Dependent {
                    id: source,
                    key: fact_key,
                    path,
                });
            }
        }
        result.complete = true;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Assessment, Claim, Observation, Store, embedding::Hashed};

    #[test]
    fn budgets_count_the_root_shared_edges_and_returned_path_ids() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path(), Hashed).unwrap();
        let mut ns = store.namespace("demo").unwrap();
        let root = ns
            .observe(
                Observation {
                    origin: "notice".into(),
                    text: "Open".into(),
                    reported_by: "desk".into(),
                    occurred_at: None,
                },
                None,
            )
            .unwrap();
        let mut derive = |key: &str, premises: &[&str]| {
            ns.derive(
                key,
                Claim {
                    author: "planner".into(),
                    text: key.into(),
                    premises: premises.iter().map(|s| s.to_string()).collect(),
                    assessment: Assessment::Unassessed,
                },
            )
            .unwrap()
        };
        let a = derive("first", &[&root]);
        let b = derive("second", &[&root]);
        let c = derive("third", &[&a, &b]);

        // The second edge to the same child costs an edge but no extra node.
        let all = ns.impact_with_limits(&root, 4, 4, 7).unwrap();
        assert!(all.complete);
        assert_eq!(all.dependents.len(), 3);
        assert_eq!(all.dependents[2].id, c);
        assert_eq!(
            all.dependents[2].path,
            [c, all.dependents[0].id.clone(), root.clone()]
        );
        for (nodes, edges, paths, count) in [(3, 4, 7, 2), (4, 3, 7, 3), (4, 4, 6, 2), (4, 1, 7, 0)]
        {
            let partial = ns.impact_with_limits(&root, nodes, edges, paths).unwrap();
            assert!(!partial.complete);
            assert_eq!(partial.dependents.len(), count);
        }
    }
}
