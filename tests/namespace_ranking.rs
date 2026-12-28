use palimpsest::embedding::{DIM, Embedder, Hashed, Role, Space};
use palimpsest::{Assessment, Claim, Error, Namespace, Observation, RecallMode, Store};
use serde_json::{Value, json};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

struct Fixed;

impl Embedder for Fixed {
    fn space(&self) -> Space {
        Space {
            provider: "namespace-fixture",
            ..Hashed.space()
        }
    }

    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
        // Unit vectors with exactly representable cosines. The two ties are
        // distinct passages so diversity selection need not discard either.
        let mut v = vec![0.; DIM];
        match (role, text) {
            (Role::Query, _) | (_, "obsolete" | "foreign") => v[0] = 1.,
            (_, "current") => v[..5].copy_from_slice(&[0.75, 0.5, 0.25, 0.25, 0.25]),
            (_, "left" | "right") => {
                v[0] = 0.5;
                v[5..8].fill(if text == "left" { 0.5 } else { -0.5 });
            }
            _ => v[8] = 1.,
        }
        Ok(v)
    }
}

fn report(text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: format!("report/{text}"),
        reported_by: "station".into(),
        occurred_at: None,
    }
}

fn claim(text: &str, source: &str) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        premises: vec![source.into()],
        assessment: Assessment::Unassessed,
    }
}

// Hold IDs and timestamps fixed, including the lexical tiebreaker.
fn pair(root: &Path, seed: impl FnOnce(&mut Namespace<'_>)) -> (Store, Store) {
    let isolated = root.join("isolated");
    let snapshot = root.join("snapshot");
    let shared = root.join("shared");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&isolated)
        .unwrap();
    {
        let mut store = Store::open(&isolated, Fixed).unwrap();
        seed(&mut store.namespace("a").unwrap());
    }
    Store::export_snapshot(&isolated, &snapshot).unwrap();
    Store::restore_snapshot(&snapshot, &shared, Fixed).unwrap();
    (
        Store::open(&isolated, Fixed).unwrap(),
        Store::open(&shared, Fixed).unwrap(),
    )
}

fn hits(store: &mut Store, mode: RecallMode, limit: usize) -> Vec<Value> {
    let page = store
        .namespace("a")
        .unwrap()
        .recall("zephyr quokka", limit, Some(mode))
        .unwrap();
    assert_eq!(page.namespace, "a");
    assert_eq!(page.mode, mode);
    page.hits.into_iter().map(|hit| json!(hit)).collect()
}

#[test]
fn lexical_statistics_can_swap_the_winner_without_returning_foreign_records() {
    use RecallMode::Lexical;
    let dir = tempfile::tempdir().unwrap();
    let (mut isolated, mut shared) = pair(dir.path(), |a| {
        let z = a.observe(report("zephyr entry"), None).unwrap();
        let q = a.observe(report("quokka entry"), None).unwrap();
        a.observe(report("amendment"), Some(&z)).unwrap();
        a.observe_with_links(report("objection"), None, Some(&q), None)
            .unwrap();
        for text in ["north", "east", "south"] {
            a.observe(report(text), None).unwrap();
        }
    });
    let baseline = hits(&mut isolated, Lexical, 20);
    assert_eq!(baseline.len(), 2);
    assert!(baseline[0]["id"].as_str().unwrap() < baseline[1]["id"].as_str().unwrap());
    assert_eq!(hits(&mut isolated, Lexical, 1), baseline[..1]);
    assert_eq!(hits(&mut shared, Lexical, 1), baseline[..1]);
    assert_eq!(hits(&mut shared, Lexical, 20), baseline);
    let local_id = baseline[0]["id"].as_str().unwrap();
    let mut b = shared.namespace("b").unwrap();
    assert!(b.observe(report("foreign"), Some(local_id)).is_err());
    assert!(
        b.observe_with_links(report("foreign"), None, Some(local_id), None)
            .is_err()
    );
    for (word, count, winner) in [
        ("quokka", 5, "zephyr entry"),
        ("zephyr", 12, "quokka entry"),
    ] {
        let mut b = shared.namespace("b").unwrap();
        let target = b.observe(report(word), None).unwrap();
        for _ in 1..count {
            b.observe(report(word), Some(&target)).unwrap();
        }
        // Compare whole hits, including links, labels and correction previews.
        let mut expected = baseline.clone();
        expected.sort_by_key(|hit| hit["excerpt"] != winner);
        assert_eq!(expected[0]["excerpt"], winner);
        assert_eq!(expected[0]["context"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(hits(&mut shared, Lexical, 1), expected[..1]);
        assert_eq!(hits(&mut shared, Lexical, 20), expected);
    }
}

#[test]
fn semantic_recall_keeps_local_heads_and_ties_among_stronger_foreign_matches() {
    use RecallMode::Semantic;
    let dir = tempfile::tempdir().unwrap();
    let (mut isolated, mut shared) = pair(dir.path(), |a| {
        let source = a.observe(report("source"), None).unwrap();
        let old = a.derive("plan", claim("obsolete", &source)).unwrap();
        a.revise("plan", &[old], claim("current", &source)).unwrap();
        a.observe(report("amendment"), Some(&source)).unwrap();
        for text in ["left", "right"] {
            a.observe(report(text), None).unwrap();
        }
    });
    let mut b = shared.namespace("b").unwrap();
    let source = b.observe(report("foreign"), None).unwrap();
    b.derive("plan", claim("foreign", &source)).unwrap();
    // Exceed the shared vector fetch sizes for limits 1 and 2 (60 and 120).
    for _ in 0..125 {
        b.observe(report("foreign"), Some(&source)).unwrap();
    }

    let baseline = hits(&mut isolated, Semantic, 20);
    assert_eq!(baseline.len(), 3);
    assert_eq!(baseline[0]["key"], "plan");
    assert_eq!(baseline[0]["versions"][0]["excerpt"], "current");
    assert_eq!(
        baseline[0]["versions"][0]["context"]["items"][0]["excerpt"],
        "amendment"
    );
    assert_eq!(baseline[0]["reason"]["similarity"], 0.75);
    for tie in &baseline[1..] {
        assert_eq!(tie["reason"]["similarity"], 0.5);
    }
    assert_ne!(baseline[1]["id"], baseline[2]["id"]);
    let current = baseline[0]["matched_id"].as_str().unwrap().to_owned();
    let selected = shared
        .namespace("a")
        .unwrap()
        .score("zephyr quokka", &[current.clone(), source.clone()])
        .unwrap();
    assert_eq!(selected.unavailable_ids, [source]);
    assert_eq!(selected.scores.len(), 1);
    assert_eq!(selected.scores[0].id, current);
    assert_eq!(selected.scores[0].similarity, 0.75);
    for store in [&mut isolated, &mut shared] {
        assert_eq!(hits(store, Semantic, 1), baseline[..1]);
        let two = hits(store, Semantic, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0], baseline[0]);
        assert!(baseline[1..].contains(&two[1]));
        let mut all = hits(store, Semantic, 20);
        assert_eq!(all.len(), baseline.len());
        // No contract for the relative order of equal similarities.
        if all[1] == baseline[2] {
            all.swap(1, 2);
        }
        assert_eq!(all, baseline);
    }
}
