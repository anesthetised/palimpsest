use palimpsest::{Assessment, Claim, Namespace, Observation};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seed {
    id: String,
    text: String,
    origin: Option<String>,
    corrects: Option<String>,
    contradicts: Option<String>,
    key: Option<String>,
    #[serde(default)]
    premises: Vec<String>,
    supersedes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub query: String,
    pub evidence: BTreeSet<String>,
    /// Each detail maps to alternative observation IDs that state it.
    pub facts: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    pub related: BTreeSet<String>,
}

pub struct Label {
    pub name: String,
    pub origin: Option<String>,
}

pub type Labels = BTreeMap<String, Label>;

pub fn seed(ns: &mut Namespace<'_>) -> Result<Labels, Box<dyn std::error::Error>> {
    seed_records(ns, include_str!("v1/records.json"))
}

pub fn seed_cases(ns: &mut Namespace<'_>) -> Result<Labels, Box<dyn std::error::Error>> {
    seed_records(ns, include_str!("cases/records.json"))
}

pub fn seed_records(
    ns: &mut Namespace<'_>,
    data: &str,
) -> Result<Labels, Box<dyn std::error::Error>> {
    let rows: Vec<Seed> = serde_json::from_str(data)?;
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    let mut labels = Labels::new();
    for row in rows {
        let (rid, origin) = if let Some(key) = row.key {
            let claim = Claim {
                text: row.text,
                author: "planner".into(),
                premises: row.premises.iter().map(|p| ids[p].clone()).collect(),
                assessment: Assessment::Unassessed,
            };
            let rid = match row.supersedes {
                Some(old) => ns.revise(&key, std::slice::from_ref(&ids[&old]), claim)?,
                None => ns.derive(&key, claim)?,
            };
            (rid, None)
        } else {
            let origin = row.origin.unwrap_or_else(|| row.id.clone());
            let report = Observation {
                text: row.text,
                origin: origin.clone(),
                reported_by: "dispatch".into(),
                occurred_at: None,
            };
            let target = row.corrects.as_ref().map(|name| ids[name].as_str());
            let dispute = row.contradicts.as_ref().map(|name| ids[name].as_str());
            (
                ns.observe_with_links(report, target, dispute, None)?,
                Some(origin),
            )
        };
        assert!(ids.insert(row.id.clone(), rid.clone()).is_none());
        labels.insert(
            rid,
            Label {
                name: row.id,
                origin,
            },
        );
    }
    Ok(labels)
}

pub fn questions(
    split: &str,
    labels: &Labels,
) -> Result<Vec<Question>, Box<dyn std::error::Error>> {
    let data = match split {
        "dev" => include_str!("v1/dev.json"),
        "held-out" => include_str!("v1/held-out.json"),
        "cases" => include_str!("cases/questions.json"),
        _ => return Err("unknown fixture split".into()),
    };
    let questions: Vec<Question> = serde_json::from_str(data)?;
    let origins: BTreeMap<_, _> = labels
        .values()
        .filter_map(|label| Some((&label.name, label.origin.as_ref()?)))
        .collect();
    for q in &questions {
        let mut expected = BTreeSet::new();
        for (fact, alternatives) in &q.facts {
            assert!(!fact.trim().is_empty() && !alternatives.is_empty());
            for record in alternatives {
                let origin = origins
                    .get(record)
                    .unwrap_or_else(|| panic!("unknown observation {record}"));
                expected.insert((*origin).clone());
            }
        }
        assert_eq!(q.evidence, expected, "inconsistent origins for {}", q.query);
        for name in &q.related {
            assert!(
                labels
                    .values()
                    .any(|l| l.name == *name && l.origin.is_none()),
                "missing claim {name}"
            );
        }
    }
    Ok(questions)
}
