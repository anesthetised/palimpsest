use palimpsest::embedding::{DIM, Embedder, Hashed, Role, Space};
use palimpsest::{Assessment, Claim, Error, Namespace, Observation, RecallMode, Store};
use serde_json::json;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;
use yantrikdb::YantrikDB;

fn private() -> TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .unwrap()
}

#[derive(Clone, Default)]
struct Encoder(Arc<AtomicUsize>);

impl Embedder for Encoder {
    fn space(&self) -> Space {
        Space {
            provider: "visibility-fixture",
            ..Hashed.space()
        }
    }

    fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
        if role == Role::Passage {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        let mut v = vec![0.; DIM];
        match (role, text) {
            (Role::Query, _) | (_, "quokka quokka") => v[0] = 1.,
            (_, "quokka entry") => v[..4].fill(0.5),
            _ => v[4] = 1.,
        }
        Ok(v)
    }
}

fn report(text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: "message".into(),
        reported_by: "dispatch".into(),
        occurred_at: None,
    }
}

fn claim(source: &str) -> Claim {
    Claim {
        text: "quokka quokka".into(),
        author: "planner".into(),
        premises: vec![source.into()],
        assessment: Assessment::Unassessed,
    }
}

fn forget(dir: &Path, id: &str) {
    let preview = Store::forget(dir, "demo", id, None).unwrap();
    Store::forget(dir, "demo", id, Some(&preview.token)).unwrap();
}

#[test]
fn hidden_matches_cannot_change_term_statistics_or_fill_candidate_windows() {
    use RecallMode::{Lexical, Semantic};
    let dir = private();
    let mut store = Store::open(dir.path(), Encoder::default()).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let winner = ns.observe(report("quokka entry"), None).unwrap();
    for text in ["zephyr entry", "zephyr message", "north", "south"] {
        ns.observe(report(text), None).unwrap();
    }
    let top = |ns: &mut Namespace<'_>| {
        [
            ("quokka zephyr", Lexical),
            ("quokka", Lexical),
            ("quokka", Semantic),
        ]
        .map(|(query, mode)| json!(ns.recall(query, 1, Some(mode)).unwrap().hits))
    };
    let clean = top(&mut ns);
    for hits in &clean {
        assert_eq!(hits[0]["id"], winner);
    }

    // Make quokka common and crowd the 60 nearest vector candidates.
    let root = ns.observe(report("quokka quokka"), None).unwrap();
    for i in 0..64 {
        ns.derive(&format!("plan/{i}"), claim(&root)).unwrap();
    }
    for (with_matches, baseline) in top(&mut ns).iter().zip(&clean) {
        assert_ne!(with_matches, baseline);
    }
    drop(store);
    forget(dir.path(), &root);
    let mut store = Store::open(dir.path(), Encoder::default()).unwrap();
    assert_eq!(top(&mut store.namespace("demo").unwrap()), clean);
}

#[test]
fn reindex_preserves_visibility_and_recovery_in_the_new_space() {
    let dir = private();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let root = ns.observe(report("quokka quokka"), None).unwrap();
    let dependent = ns.derive("plan", claim(&root)).unwrap();
    let visible = ns.observe(report("quokka entry"), None).unwrap();
    drop(store);
    forget(dir.path(), &root);
    assert_eq!(Store::reindex(dir.path(), Encoder::default()).unwrap(), 1);

    let mut store = Store::open(dir.path(), Encoder::default()).unwrap();
    assert!(store.passage("demo", &visible).is_ok());
    for id in ["absent-id", &root, &dependent] {
        assert!(matches!(store.passage("demo", id), Err(Error::Invalid(_))));
        let mut ns = store.namespace("demo").unwrap();
        let selection = ns.score("query", &[visible.clone(), id.into()]).unwrap();
        assert_eq!(
            json!(selection),
            json!({
                "namespace": "demo", "generation": 1,
                "scores": [{"id": visible, "similarity": 0.5}],
                "complete": false, "unavailable_ids": [id]
            })
        );
    }
    let missing = |store: &mut Store| {
        json!(
            store
                .namespace("demo")
                .unwrap()
                .score("query", &["absent-id".into()])
                .unwrap()
        )
    };
    let before_recovery = missing(&mut store);
    let mut ns = store.namespace("demo").unwrap();
    let result = ns.score("query", std::slice::from_ref(&visible)).unwrap();
    assert!(result.complete);
    assert_eq!(result.generation, 1);
    assert_eq!(result.scores[0].id, visible);
    assert_eq!(result.scores[0].similarity, 0.5);
    drop(store);

    let preview = Store::recover(dir.path(), "demo", &root, None).unwrap();
    Store::recover(dir.path(), "demo", &root, Some(&preview.token)).unwrap();
    let mut store = Store::open(dir.path(), Encoder::default()).unwrap();
    assert_eq!(missing(&mut store), before_recovery);
    let mut ns = store.namespace("demo").unwrap();
    let result = ns.score("query", &[root, dependent]).unwrap();
    assert!(result.complete);
    assert_eq!(result.generation, 1);
    assert_eq!(result.scores.len(), 2);
    assert!(result.scores.iter().all(|s| s.similarity == 1.));
}

#[test]
fn passage_reuse_skips_hidden_observations_before_the_row_limit() {
    let source = private();
    let destination = private();
    let mut store = Store::open(source.path(), Encoder::default()).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let root = ns.observe(report("initial"), None).unwrap();
    ns.observe(report("amendment"), Some(&root)).unwrap();
    drop(store);

    // Put the last eligible passage beyond the first 8,192 physical rows.
    {
        let path = source.path().join("memory.db");
        let db = YantrikDB::new(path.to_str().unwrap(), DIM).unwrap();
        db.conn().execute_batch(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 8192)
             INSERT INTO memories (rid, text, embedding, namespace, source, metadata, created_at, updated_at, last_access)
             SELECT n, 'note ' || n, embedding, namespace, source, metadata, 1, 1, 1
               FROM memories, seq WHERE text = 'initial';",
        ).unwrap();
    }
    forget(source.path(), &root);

    let model = Encoder::default();
    let mut rebuilt =
        Store::open_reusing_passages(destination.path(), model.clone(), source.path()).unwrap();
    let mut ns = rebuilt.namespace("demo").unwrap();
    ns.observe(report("note 8192"), None).unwrap();
    assert_eq!(model.0.load(Ordering::SeqCst), 0);
    for text in ["initial", "amendment"] {
        ns.observe(report(text), None).unwrap();
    }
    assert_eq!(model.0.load(Ordering::SeqCst), 2);
}

#[test]
fn the_visible_index_serves_every_namespace_and_keeps_up_with_writes() {
    let dir = private();
    let mut store = Store::open(dir.path(), Encoder::default()).unwrap();
    let mut other = store.namespace("other").unwrap();
    let expected = other.observe(report("quokka entry"), None).unwrap();
    for text in ["zephyr entry", "zephyr message", "north", "south"] {
        other.observe(report(text), None).unwrap();
    }
    let top = |store: &mut Store| {
        json!(
            store
                .namespace("other")
                .unwrap()
                .recall("quokka zephyr", 1, Some(RecallMode::Lexical))
                .unwrap()
                .hits
        )[0]["id"]
            .clone()
    };
    assert_eq!(top(&mut store), expected);
    let mut demo = store.namespace("demo").unwrap();
    let root = demo.observe(report("quokka quokka"), None).unwrap();
    for i in 0..6 {
        demo.derive(&format!("route/{i}"), claim(&root)).unwrap();
    }
    assert_ne!(top(&mut store), expected);
    drop(store);
    forget(dir.path(), &root);

    let model = Encoder::default();
    let mut store = Store::open(dir.path(), model.clone()).unwrap();
    assert_eq!(top(&mut store), expected);
    let mut ns = store.namespace("demo").unwrap();
    // Cross the backend queue boundary, then reopen without encoding again.
    for i in 0..260 {
        ns.observe(report(&format!("independent item {i}")), None)
            .unwrap();
    }
    let last = ns.observe(report("unique marker"), None).unwrap();
    let read = |ns: &mut Namespace<'_>| {
        assert!(ns.get(&root).is_err());
        assert_eq!(
            json!(
                ns.recall("unique", 1, Some(RecallMode::Lexical))
                    .unwrap()
                    .hits
            )[0]["id"],
            last
        );
    };
    read(&mut ns);
    drop(store);
    let mut store = Store::open(dir.path(), model.clone()).unwrap();
    read(&mut store.namespace("demo").unwrap());
    assert_eq!(model.0.load(Ordering::SeqCst), 261);
}
