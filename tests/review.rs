use palimpsest::embedding::Hashed;
use palimpsest::{Assessment, Basis, Claim, Confidence, Error, Observation, Record, Store};
use serde_json::json;

fn report(origin: &str) -> Observation {
    Observation {
        text: format!("Report from {origin}"),
        origin: origin.into(),
        reported_by: "dispatch".into(),
        occurred_at: None,
    }
}

fn claim(ids: &[&str]) -> Claim {
    Claim {
        author: "planner".into(),
        text: "Use the reported deadline".into(),
        premises: ids.iter().map(|s| s.to_string()).collect(),
        assessment: Assessment::Assessed {
            confidence: Confidence::Supported,
            basis: vec![Basis::Inference],
            rationale: "Based on the dispatch reports".into(),
        },
    }
}

#[test]
fn review_follows_original_premises_and_applies_an_explicit_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let a = ns.observe(report("first"), None).unwrap();
    let copy = ns.observe(report("first"), None).unwrap();
    let initial = ns.derive("plan", claim(&[&a])).unwrap();
    let child = ns.derive("reminder", claim(&[&initial, &copy])).unwrap();
    let fix = ns.observe(report("correction"), Some(&a)).unwrap();
    let current = ns
        .revise("plan", std::slice::from_ref(&initial), claim(&[&fix]))
        .unwrap();
    let before = json!(ns.get(&child).unwrap());
    let page = json!(ns.review(None, None, 20).unwrap());
    assert_eq!(page["candidates"].as_array().unwrap().len(), 1);
    let item = &page["candidates"][0];
    assert_eq!(item["id"], child);
    assert_eq!(item["origin_count"], 1);
    let reasons = item["reasons"].as_array().unwrap();
    assert!(reasons.contains(&json!({"code":"corrected_premise","path":[child,initial,a,fix]})));
    assert!(reasons.contains(&json!({"code":"revised_premise","path":[child,initial,current]})));
    let Record::Claim { recorded_at, .. } = ns.get(&current).unwrap() else {
        panic!()
    };
    let boundary = ns.review(Some(recorded_at), None, 20).unwrap();
    assert!(boundary.candidates.iter().all(|c| c.id != current));
    let aged = json!(ns.review(Some(recorded_at + 1.), None, 20).unwrap());
    assert_eq!(aged["candidates"].as_array().unwrap().len(), 2);
    assert!(
        aged["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != initial)
    );
    assert_eq!(before, json!(ns.get(&child).unwrap()));
    assert_eq!(json!(ns.resolve("plan").unwrap())[0]["id"], current);
    assert_eq!(ns.history(&current).unwrap(), [current, initial]);
    assert!(matches!(ns.review(None, None, 0), Err(Error::Invalid(_))));
    assert!(matches!(
        ns.review(Some(f64::NAN), None, 1),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn empty_pages_advance_and_oversized_graphs_are_identified() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let foreign = store
        .namespace("other")
        .unwrap()
        .observe(report("hidden"), None)
        .unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let ids: Vec<_> = (0..128)
        .map(|i| ns.observe(report(&format!("message-{i}")), None).unwrap())
        .collect();
    let mut wide = claim(&[]);
    wide.premises = ids.clone();
    let large = ns.derive("wide", wide).unwrap();
    let small = ns.derive("small", claim(&[&ids[0]])).unwrap();
    let mut after = None;
    let mut incomplete = Vec::new();
    let mut found = Vec::new();
    let mut pages = 0;
    loop {
        let page = ns
            .review(Some(4_000_000_000.), after.as_deref(), 10)
            .unwrap();
        assert_eq!(page.namespace, "demo");
        pages += 1;
        found.extend(page.candidates.into_iter().map(|c| c.id));
        incomplete.extend(page.incomplete_ids);
        let Some(next) = page.next_after else { break };
        assert_ne!(next, foreign);
        assert!(after.is_none_or(|old| old < next));
        after = Some(next);
    }
    assert_eq!(pages, 13);
    assert_eq!(found, [small]);
    assert_eq!(incomplete, std::slice::from_ref(&large));
    assert_eq!(ns.explain(&large).unwrap().origins.len(), 128);
    assert_eq!(ns.impact(&ids[0]).unwrap().dependents.len(), 2);
    drop(store);
    let path = dir.path().join("memory.db");
    let db = yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
    let stats: (i64, i64) = db
        .conn()
        .query_row(
            "SELECT COUNT(*), SUM(access_count) FROM memories",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stats, (131, 0));
}

#[test]
fn explicit_links_survive_review_and_shared_origins_count_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let a = ns.observe(report("original"), None).unwrap();
    let b = ns
        .observe_with_links(report("other"), None, None, Some(&a))
        .unwrap();
    ns.observe_with_links(report("original"), None, None, Some(&a))
        .unwrap();
    ns.observe_with_links(report("other"), None, None, Some(&a))
        .unwrap();
    let conflict = ns
        .observe_with_links(report("disputed"), None, Some(&a), None)
        .unwrap();
    drop(store);
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let first = json!(ns.review(None, None, 20).unwrap());
    assert_eq!(json!(ns.review(None, None, 20).unwrap()), first);
    let items = first["candidates"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let group = items.iter().find(|c| c["id"] == a).unwrap();
    assert_eq!(group["origin_count"], 2);
    assert_eq!(
        group["reasons"],
        json!([{"code":"unsummarized","related_ids":[b]}])
    );
    let disagreement = items.iter().find(|c| c["id"] == conflict).unwrap();
    assert_eq!(
        disagreement["reasons"],
        json!([{"code":"contradiction","other_id":a}])
    );
    let summary = ns.derive("summary", claim(&[&a, &b])).unwrap();
    assert_eq!(
        json!(ns.review(None, None, 20).unwrap())["candidates"],
        json!([disagreement])
    );
    let latest = ns.revise("summary", &[summary], claim(&[&a])).unwrap();
    assert_eq!(json!(ns.review(None, None, 20).unwrap()), first);
    let correction = ns.observe(report("new"), Some(&a)).unwrap();
    let after = json!(ns.review(None, None, 20).unwrap());
    let candidates = after["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.contains(disagreement));
    assert!(
        candidates.contains(&json!({"id":latest,"origin_count":1,"reasons":[
            {"code":"corrected_premise","path":[latest,a,correction]}
        ]}))
    );
    assert!(ns.get(&conflict).is_ok());
    assert!(ns.get(&a).is_ok());
}

#[test]
fn impact_tracks_exact_premises_through_replaced_versions_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let original = ns.observe(report("first"), None).unwrap();
    let copy = ns
        .observe_with_links(report("first"), None, None, Some(&original))
        .unwrap();
    let dispute = ns
        .observe_with_links(report("other"), None, Some(&original), None)
        .unwrap();
    ns.derive("unrelated", claim(&[&copy, &dispute])).unwrap();
    let plan = ns.derive("plan", claim(&[&original])).unwrap();
    let reminder = ns.derive("reminder", claim(&[&plan])).unwrap();
    let before = ns.impact(&original).unwrap();
    assert!(before.complete);
    assert_eq!(before.dependents.len(), 2);
    assert_eq!(before.dependents[0].id, plan);
    assert_eq!(before.dependents[1].id, reminder);
    let fix = ns.observe(report("correction"), Some(&original)).unwrap();
    let current = ns
        .revise("plan", std::slice::from_ref(&plan), claim(&[&fix]))
        .unwrap();
    drop(store);

    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let ns = store.namespace("demo").unwrap();
    assert_eq!(
        json!(ns.impact(&original).unwrap()),
        json!({
            "namespace":"demo", "premise_id":original, "complete":true,
            "dependents":[{"id":reminder,"key":"reminder","path":[reminder,plan,original]}]
        })
    );
    assert_eq!(ns.impact(&plan).unwrap().dependents[0].id, reminder);
    assert_eq!(ns.impact(&fix).unwrap().dependents[0].id, current);
    let leaf = ns.impact(&current).unwrap();
    assert!(leaf.complete && leaf.dependents.is_empty());
}

#[test]
fn impact_prefers_a_direct_path_and_follows_explicit_reuse_of_an_old_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let origin = ns.observe(report("source"), None).unwrap();
    let initial = ns.derive("plan", claim(&[&origin])).unwrap();
    let revised = ns
        .revise("plan", std::slice::from_ref(&initial), claim(&[&initial]))
        .unwrap();
    let child = ns.derive("reminder", claim(&[&origin, &revised])).unwrap();
    let impact = ns.impact(&origin).unwrap();
    assert!(impact.complete);
    assert_eq!(impact.dependents.len(), 2);
    assert_eq!(impact.dependents[0].path, [child, origin.clone()]);
    assert_eq!(impact.dependents[1].path, [revised, initial, origin]);
}

#[test]
fn impact_rejects_links_from_another_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let source = store
        .namespace("demo")
        .unwrap()
        .observe(report("public"), None)
        .unwrap();
    let mut other = store.namespace("private").unwrap();
    let secret = other.observe(report("hidden"), None).unwrap();
    let foreign = other.derive("plan", claim(&[&secret])).unwrap();
    drop(store);
    {
        // Simulate a corrupted import that bypasses the namespace writer.
        let path = dir.path().join("memory.db");
        let db =
            yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        assert_eq!(
            db.conn()
                .execute(
                    "UPDATE record_links SET target_rid = ?1 WHERE source_rid = ?2",
                    [&source, &foreign]
                )
                .unwrap(),
            1
        );
    }
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let ns = store.namespace("demo").unwrap();
    for id in [&source, &foreign, "missing"] {
        let err = ns.impact(id).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)));
        assert!(!err.to_string().contains(&foreign));
    }
}
