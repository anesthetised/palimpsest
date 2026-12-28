//! Test-only recording-time experiment. Compare a projection of a complete
//! graph with ordinary public reads of independently written prefix stores.
mod fixture;

use fixture::private;
use palimpsest::embedding::{DIM, Hashed};
use palimpsest::{Assessment, Change, Claim, Namespace, Observation, RecallHit, Record, Store};
use std::collections::{BTreeMap, BTreeSet};

type Name = &'static str;
type Ids = BTreeMap<Name, String>;

const LATE: Name = "East desk confirmed A";
const DAY: i64 = 86_400;
const MON: i64 = 4 * DAY;
const TUE: i64 = MON + DAY;
const WED: i64 = TUE + DAY;
const THU: i64 = WED + DAY;
const FRI: i64 = THU + DAY;
const SAT: i64 = FRI + DAY;

enum Event {
    Report(i64, Option<Name>),
    Correction(Name),
    Objection(Name),
    Conclusion(Name, Name, Option<Name>), // key, premise, predecessor
}

use Event::*;

// Equal recording times form one cutoff group, even for dependent writes.
const HISTORY: &[(i64, Name, Event)] = &[
    (MON, "Gate A announced", Report(MON, None)),
    (MON, "Use A", Conclusion("plan", "Gate A announced", None)),
    (MON, "Print map A", Conclusion("map", "Use A", None)),
    (TUE, "Moved to B", Report(TUE, Some("Gate A announced"))),
    (
        TUE,
        "Use B",
        Conclusion("plan", "Moved to B", Some("Use A")),
    ),
    (WED, LATE, Report(MON, Some("Gate A announced"))),
    (WED, "Credit east", Conclusion("log", LATE, None)),
    (THU, "A was closed", Objection("Use A")),
    (THU, "It was west desk", Correction(LATE)),
    (
        FRI,
        "Stay at A",
        Conclusion("alternative", "Gate A announced", None),
    ),
    (FRI, "Check lights", Report(FRI, None)),
    (FRI, "Run checks", Conclusion("audit", "Check lights", None)),
    // Nine competing corrections overflow an eight-item preview only now.
    (SAT, "edit 1", Correction(LATE)),
    (SAT, "edit 2", Correction(LATE)),
    (SAT, "edit 3", Correction(LATE)),
    (SAT, "edit 4", Correction(LATE)),
    (SAT, "edit 5", Correction(LATE)),
    (SAT, "edit 6", Correction(LATE)),
    (SAT, "edit 7", Correction(LATE)),
    (SAT, "edit 8", Correction(LATE)),
];

fn prefix<T>(through: i64, read: impl FnOnce(&Namespace<'_>, &Ids) -> T) -> T {
    let dir = private();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("terminal").unwrap();
    let mut ids = Ids::new();
    for &(at, name, ref event) in HISTORY {
        if at > through {
            break;
        }
        let report = |occurred_at| Observation {
            text: name.into(),
            origin: name.into(),
            reported_by: "dispatch".into(),
            occurred_at,
        };
        let id = match *event {
            Report(time, related) => ns.observe_with_links(
                report(Some(time)),
                None,
                None,
                related.map(|target| ids[target].as_str()),
            ),
            Objection(target) => {
                ns.observe_with_links(report(None), None, Some(&ids[target]), None)
            }
            Correction(target) => ns.observe(report(None), Some(&ids[target])),
            Conclusion(key, premise, previous) => {
                let claim = Claim {
                    text: name.into(),
                    author: "planner".into(),
                    assessment: Assessment::Unassessed,
                    premises: vec![ids[premise].clone()],
                };
                match previous {
                    None => ns.derive(key, claim),
                    Some(old) => ns.revise(key, std::slice::from_ref(&ids[old]), claim),
                }
            }
        }
        .unwrap();
        assert!(ids.insert(name, id).is_none());
    }
    drop(store);

    // The writer supplies its own clock and rejects a competing first write.
    // Model both in a stopped temporary store, as in tests/memory.rs.
    {
        let path = dir.path().join("memory.db");
        let db = yantrikdb::YantrikDB::new(path.to_str().unwrap(), DIM).unwrap();
        for (at, name, _) in &HISTORY[..ids.len()] {
            db.conn()
                .execute(
                    "UPDATE memories SET created_at=?1 WHERE rid=?2",
                    (at, &ids[name]),
                )
                .unwrap();
        }
        db.conn()
            .execute(
                "UPDATE memories SET fact_key='plan',
                 metadata=json_set(metadata,'$.fact_key','plan')
                 WHERE fact_key='alternative'",
                [],
            )
            .unwrap();
    }
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    read(&store.namespace("terminal").unwrap(), &ids)
}

fn name(ids: &Ids, id: &str) -> Name {
    ids.iter().find(|(_, value)| *value == id).unwrap().0
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    at: f64,
    occurred: Option<i64>,
    key: Option<String>,
    premise: Option<Name>,
    related: Option<Name>,
    change: Option<(Change, Name)>,
}
type Graph = BTreeMap<Name, Node>;

// Read only links declared by each writer. Ignore today's heads, backlinks
// and warnings. This fixture has single-premise proofs and disputes claims only.
fn graph(ns: &Namespace<'_>, ids: &Ids) -> Graph {
    let single = |targets: &[String]| {
        assert!(targets.len() <= 1);
        targets.first().map(|id| name(ids, id))
    };
    let mut nodes = Graph::new();
    for (&label, id) in ids {
        let node = match ns.get(id).unwrap() {
            Record::Observation {
                recorded_at,
                report,
                corrects,
                contradicts,
                related_to,
                ..
            } => Node {
                at: recorded_at,
                occurred: report.occurred_at,
                related: single(&related_to),
                change: single(&corrects)
                    .map(|t| (Change::Correction, t))
                    .or_else(|| single(&contradicts).map(|t| (Change::Contradiction, t))),
                ..Node::default()
            },
            Record::Claim {
                recorded_at,
                key,
                claim,
                supersedes,
                ..
            } => Node {
                at: recorded_at,
                key: Some(key),
                premise: single(&claim.premises),
                change: single(&supersedes).map(|t| (Change::Revision, t)),
                ..Node::default()
            },
        };
        nodes.insert(label, node);
    }
    nodes
}

fn through(all: &Graph, time: i64, suppressed: &[Name]) -> Option<Graph> {
    let mut view = all.clone();
    view.retain(|_, node| node.at <= time as f64);
    // Fail closed on a current denial or a missing target. Deleting a
    // suppressed successor from this set would resurrect its predecessor.
    if suppressed
        .iter()
        .any(|&id| !all.contains_key(id) || view.contains_key(id))
    {
        return None;
    }
    for node in view.values() {
        let targets = [node.premise, node.related, node.change.map(|(_, to)| to)];
        if targets
            .into_iter()
            .flatten()
            .any(|id| !view.contains_key(id))
        {
            return None;
        }
    }
    Some(view)
}

fn changes(view: &Graph, target: Name) -> impl Iterator<Item = (Change, Name)> + '_ {
    view.iter().filter_map(move |(&from, node)| {
        let (kind, to) = node.change?;
        (target == to).then_some((kind, from))
    })
}

// A proof follows its exact premises even when a newer claim exists.
fn proof(view: &Graph, root: Name) -> (Name, BTreeMap<Vec<Name>, Change>) {
    let mut path = vec![root];
    let mut reasons = BTreeMap::new();
    loop {
        let node = *path.last().unwrap();
        for (kind, from) in changes(view, node) {
            let mut witness = path.clone();
            witness.push(from);
            reasons.insert(witness, kind);
        }
        let Some(next) = view[node].premise else {
            return (node, reasons);
        };
        path.push(next);
    }
}

fn compare(view: &Graph, ns: &Namespace<'_>, ids: &Ids) {
    assert_eq!(view, &graph(ns, ids));
    let mut heads = BTreeMap::<_, BTreeSet<_>>::new();
    for (&id, node) in view {
        if let Some(key) = &node.key
            && !changes(view, id).any(|(kind, _)| kind == Change::Revision)
        {
            heads.entry(key).or_default().insert(id);
        }
    }
    if heads.is_empty() {
        let page = ns.discover("", None, 1).unwrap();
        assert!(page.keys.is_empty() && page.next_after.is_none());
    }
    let mut cursor = None;
    for (i, (&key, expected)) in heads.iter().enumerate() {
        let page = ns.discover("", cursor, 1).unwrap();
        let [summary] = page.keys.as_slice() else {
            panic!("missing key")
        };
        assert_eq!(&summary.key, key);
        assert_eq!(summary.head_count, expected.len());
        cursor = (i + 1 < heads.len()).then_some(key.as_str());
        assert_eq!(page.next_after.as_deref(), cursor);

        let resolved = ns.resolve(key).unwrap();
        let actual: BTreeSet<_> = resolved.iter().map(|r| name(ids, &r.id)).collect();
        assert_eq!(&actual, expected);
        assert_eq!(resolved.len(), expected.len());
        assert_eq!(
            summary.needs_review,
            resolved.iter().any(|r| r.needs_review)
        );
        for head in resolved {
            let (origin, mut reasons) = proof(view, name(ids, &head.id));
            assert_eq!(head.origins, [origin]);
            assert_eq!(head.needs_review, !reasons.is_empty());
            assert_eq!(head.reasons.len(), reasons.len());
            for reason in head.reasons {
                let path: Vec<_> = reason.path.iter().map(|id| name(ids, id)).collect();
                assert_eq!(reasons.remove(&path), Some(reason.change));
            }
        }
    }

    // Only direct corrections compete for the preview budget in this fixture.
    let page = ns.timeline(Some(LATE), None, None, 1).unwrap();
    if view.contains_key(LATE) {
        let RecallHit::Observation {
            context,
            corrected_by,
            ..
        } = &page.hits[0].hit
        else {
            panic!()
        };
        let corrections: BTreeSet<_> = changes(view, LATE).map(|(_, id)| id).collect();
        assert_eq!(
            corrected_by
                .iter()
                .map(|id| name(ids, id))
                .collect::<BTreeSet<_>>(),
            corrections
        );
        assert_eq!(context.complete, corrections.len() <= 8);
        let shown: BTreeSet<_> = context
            .items
            .iter()
            .map(|item| name(ids, &item.id))
            .collect();
        assert!(shown.is_subset(&corrections));
        assert_eq!(shown.len(), corrections.len().min(8));
    } else {
        assert!(page.hits.is_empty());
    }
}

#[test]
fn recording_cutoffs_match_reopened_prefixes() {
    let all = prefix(SAT, graph);
    for cutoff in [MON - 1, MON, TUE, WED - 1, WED, THU, FRI, SAT] {
        let view = through(&all, cutoff, &[]).unwrap();
        prefix(cutoff, |ns, ids| compare(&view, ns, ids));
    }
    assert_eq!(all[LATE].occurred, Some(MON));
    assert_eq!(all["It was west desk"].occurred, None);
    assert_eq!(all["Moved to B"].change, None);
    assert_eq!(all["Moved to B"].related, Some("Gate A announced"));
    assert_eq!(all["Stay at A"].key.as_deref(), Some("plan"));
    assert_eq!(all["Stay at A"].change, None);
    let (_, reasons) = proof(&all, "Print map A");
    assert_eq!(
        reasons,
        BTreeMap::from([
            (vec!["Print map A", "Use A", "Use B"], Change::Revision),
            (
                vec!["Print map A", "Use A", "A was closed"],
                Change::Contradiction
            ),
        ])
    );
}

#[test]
fn suppression_and_missing_evidence_cannot_certify_a_clean_prefix() {
    let mut all = prefix(SAT, graph);
    assert!(through(&all, MON, &["Gate A announced"]).is_none());
    assert!(through(&all, TUE, &["Use B"]).is_none());
    let successor = all.remove("Use B").unwrap();
    assert!(through(&all, TUE, &["Use B"]).is_none());
    all.insert("Use B", successor);
    all.get_mut("Moved to B").unwrap().at = FRI as f64;
    assert!(through(&all, TUE, &[]).is_none());
    all.remove("Moved to B");
    assert!(through(&all, SAT, &[]).is_none());
}

#[test]
fn timeline_before_still_uses_current_heads_and_links() {
    prefix(SAT, |ns, ids| {
        let monday = ns.timeline(None, Some(TUE as f64), None, 20).unwrap();
        let claims: Vec<_> = monday
            .hits
            .iter()
            .filter_map(|row| match &row.hit {
                RecallHit::Claim {
                    matched_id,
                    versions,
                    ..
                } => Some((name(ids, matched_id), versions[0].needs_review)),
                _ => None,
            })
            .collect();
        assert_eq!(claims, [("Print map A", true)]);
        let earlier = ns.timeline(Some(LATE), Some(THU as f64), None, 1).unwrap();
        let RecallHit::Observation {
            corrected_by,
            context,
            ..
        } = &earlier.hits[0].hit
        else {
            panic!()
        };
        assert!(corrected_by.contains(&ids["It was west desk"]));
        assert!(!context.complete);
    });
}
