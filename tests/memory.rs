use palimpsest::embedding::Hashed;
use palimpsest::{
    Assessment, Basis, Claim, Confidence, Error, Observation, RecallHit, RecallMode, RecallReason,
    Store,
};
use std::process::Command;

fn report(origin: &str, text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: origin.into(),
        reported_by: "dispatcher".into(),
        occurred_at: None,
    }
}

fn claim(text: &str, premises: &[&str]) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        premises: premises.iter().map(|s| s.to_string()).collect(),
        assessment: Assessment::Unassessed,
    }
}

#[test]
fn correction_reaches_only_dependent_claims_and_preserves_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut m = store.namespace("shipping").unwrap();
    let friday = m.observe(report("msg1", "Due Friday"), None).unwrap();
    let sftp = m.observe(report("msg2", "Deliver by SFTP"), None).unwrap();
    let mut instructions = claim("SFTP by Friday", &[&friday, &sftp]);
    let assessment = Assessment::Assessed {
        confidence: Confidence::WellSupported,
        basis: vec![Basis::DirectStatement],
        rationale: "The dispatcher specified both requirements.".into(),
    };
    instructions.assessment = assessment.clone();
    let first = m.derive("delivery.plan", instructions).unwrap();
    let next = m
        .derive("delivery.review", claim("Review Thursday", &[&first]))
        .unwrap();
    m.derive("delivery.protocol", claim("SFTP", &[&sftp]))
        .unwrap();
    assert!(m.resolve("delivery.review").unwrap()[0].reasons.is_empty());

    let wed = m
        .observe(report("msg3", "Due Wednesday"), Some(&friday))
        .unwrap();
    let current = &m.resolve("delivery.plan").unwrap()[0];
    assert!(current.needs_review);
    assert_eq!(current.claim.assessment, assessment);
    assert_eq!(
        current.reasons[0].path,
        [first.as_str(), friday.as_str(), wed.as_str()]
    );
    assert_eq!(
        m.resolve("delivery.review").unwrap()[0].reasons[0].path,
        [next.as_str(), first.as_str(), friday.as_str(), wed.as_str()]
    );
    assert!(
        m.resolve("delivery.protocol").unwrap()[0]
            .reasons
            .is_empty()
    );

    let replacement = m
        .revise(
            "delivery.plan",
            std::slice::from_ref(&first),
            claim("SFTP by Wednesday", &[&wed, &sftp]),
        )
        .unwrap();
    let stale = m.revise(
        "delivery.plan",
        std::slice::from_ref(&first),
        claim("Stale", &[&friday]),
    );
    assert!(matches!(stale, Err(Error::Conflict { actual }) if actual == [replacement.clone()]));
    drop(store);

    let mut reopened = Store::open(dir.path(), Hashed).unwrap();
    let m = reopened.namespace("shipping").unwrap();
    let heads = m.resolve("delivery.plan").unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].id, replacement);
    assert!(heads[0].reasons.is_empty());
    assert_eq!(
        m.history(&replacement).unwrap(),
        [replacement.clone(), first.clone()]
    );
    assert_eq!(m.explain(&first).unwrap().claim.assessment, assessment);
    assert_eq!(m.explain(&first).unwrap().origins, ["msg1", "msg2"]);
    assert_eq!(m.explain(&replacement).unwrap().origins, ["msg2", "msg3"]);
    for _ in 0..3 {
        let review = m.explain(&next).unwrap();
        assert_eq!(review.claim.assessment, Assessment::Unassessed);
        assert!(
            review
                .reasons
                .iter()
                .any(|r| r.path == [next.as_str(), first.as_str(), replacement.as_str()])
        );
    }
}

#[test]
fn rejects_stale_creation_invalid_references_and_invalid_assessments() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut m = store.namespace("one").unwrap();
    let a = m.observe(report("source", "Terms"), None).unwrap();
    let b = m.observe(report("source", "Same terms"), None).unwrap();
    let h = m.derive("terms", claim("A", &[&a, &b])).unwrap();
    assert_eq!(m.explain(&h).unwrap().origins, ["source"]);
    assert!(matches!(
        m.derive("terms", claim("B", &[&b])),
        Err(Error::Conflict { .. })
    ));
    assert!(m.observe(report("x", "X"), Some(&h)).is_err());
    let mut proposal = claim("Unsupported", &[&a]);
    proposal.assessment = Assessment::Assessed {
        confidence: Confidence::Supported,
        basis: vec![],
        rationale: String::new(),
    };
    assert!(m.derive("invalid", proposal).is_err());
    assert!(m.derive("invalid", claim("Empty", &[])).is_err());
    assert!(m.derive("invalid", claim("Missing", &["missing"])).is_err());
    assert!(m.resolve("invalid").unwrap().is_empty());
    let mut other = store.namespace("other").unwrap();
    assert!(other.derive("terms", claim("C", &[&a])).is_err());
    assert!(other.explain(&h).is_err());
    assert!(other.resolve("terms").unwrap().is_empty());
}

#[test]
fn long_lived_store_keeps_observations_readable_and_searchable() {
    use palimpsest::Record;

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("shipping").unwrap();
    let mut ids = Vec::new();
    for n in 1..=600 {
        let id = ns
            .observe(report(&format!("msg{n}"), &format!("shipment{n}")), None)
            .unwrap_or_else(|err| panic!("observation {n} failed: {err:?}"));
        ids.push(id);
    }

    let check = |store: &mut Store| {
        let mut ns = store.namespace("shipping").unwrap();
        for n in [1, 257, 513, 600] {
            let expected = &ids[n - 1];
            let text = format!("shipment{n}");
            let Record::Observation { report, .. } = ns.get(expected).unwrap() else {
                panic!("expected observation {n}");
            };
            assert_eq!(report.text, text);
            let page = ns.recall(&text, 1, None).unwrap();
            assert!(
                matches!(page.hits.as_slice(), [RecallHit::Observation { id, .. }] if id == expected)
            );
        }
    };
    check(&mut store);
    drop(store);
    check(&mut Store::open(dir.path(), Hashed).unwrap());
}

#[test]
fn exclusive_owner() {
    const CHILD: &str = "PALIMPSEST_TEST_LOCK_DIR";
    if let Some(path) = std::env::var_os(CHILD) {
        assert!(matches!(
            Store::open(path.as_ref(), Hashed),
            Err(Error::Busy)
        ));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let owner = Store::open(dir.path(), Hashed).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .env(CHILD, dir.path())
        .args(["--exact", "exclusive_owner"])
        .status()
        .unwrap();
    assert!(status.success());
    drop(owner);
    Store::open(dir.path(), Hashed).unwrap();
}

#[test]
fn two_summaries_do_not_make_independent_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut m = store.namespace("example").unwrap();
    let source = m.observe(report("msg1", "Route A"), None).unwrap();
    let a = m.derive("summary.a", claim("A", &[&source])).unwrap();
    let b = m.derive("summary.b", claim("A again", &[&source])).unwrap();
    let mut incorrect = claim("Two independent reports", &[&a, &b]);
    incorrect.assessment = Assessment::Assessed {
        confidence: Confidence::WellSupported,
        basis: vec![Basis::IndependentCorroboration],
        rationale: "Two summaries agree.".into(),
    };
    assert!(matches!(
        m.derive("combined", incorrect),
        Err(Error::Invalid(_))
    ));
    let id = m.derive("combined", claim("Route A", &[&a, &b])).unwrap();
    m.observe(report("msg2", "Correction to B"), Some(&source))
        .unwrap();
    let result = m.explain(&id).unwrap();
    assert_eq!(result.origins, ["msg1"]);
    assert_eq!(result.reasons.len(), 1);
    assert_eq!(result.claim.assessment, Assessment::Unassessed);
}

#[test]
fn discovery_pages_distinct_current_keys_with_literal_prefixes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("one").unwrap();
    assert!(ns.discover("", None, 1).unwrap().keys.is_empty());
    assert!(ns.discover("", None, 0).is_err());
    assert!(ns.discover("", None, 101).is_err());

    let source = ns.observe(report("msg1", "First"), None).unwrap();
    let long = "🌿".repeat(125);
    for key in ["plan.two", "plan.one", "plan_alt", "other"] {
        ns.derive(key, claim(&long, &[&source])).unwrap();
    }
    let old = ns.resolve("plan.one").unwrap().remove(0).id;
    let update = ns
        .observe(report("msg2", "Updated"), Some(&source))
        .unwrap();
    ns.revise("plan.one", &[old], claim("Revised", &[&update]))
        .unwrap();

    let page = ns.discover("", None, 2).unwrap();
    assert_eq!(page.namespace, "one");
    assert_eq!(page.keys.len(), 2);
    assert_eq!(page.keys[0].key, "other");
    assert_eq!(page.keys[0].description, Some("🌿".repeat(120)));
    assert!(page.keys[0].needs_review);
    assert_eq!(page.keys[1].key, "plan.one");
    assert_eq!(page.keys[1].description.as_deref(), Some("Revised"));
    assert_eq!(page.keys[1].head_count, 1);
    assert!(!page.keys[1].needs_review);
    assert_eq!(page.next_after.as_deref(), Some("plan.one"));
    let rest = ns.discover("", page.next_after.as_deref(), 2).unwrap();
    assert_eq!(rest.keys.len(), 2);
    assert_eq!(rest.keys[0].key, "plan.two");
    assert_eq!(rest.keys[1].key, "plan_alt");
    assert_eq!(rest.next_after, None);
    assert_eq!(ns.discover(" P ", None, 100).unwrap().keys.len(), 3);
    assert_eq!(ns.discover("plan_", None, 20).unwrap().keys.len(), 1);
    assert!(ns.discover("plan%", None, 20).unwrap().keys.is_empty());
    assert!(ns.discover("absent", None, 20).unwrap().keys.is_empty());
    let first = ns.discover("plan.", None, 1).unwrap();
    let end = ns
        .discover("plan.", first.next_after.as_deref(), 1)
        .unwrap();
    assert_eq!(end.keys[0].key, "plan.two");
    assert_eq!(end.next_after, None);
    let other = store.namespace("two").unwrap();
    assert!(other.discover("", None, 1).unwrap().keys.is_empty());
    assert_eq!(
        other.get(&source).unwrap_err().to_string(),
        other.get("missing").unwrap_err().to_string()
    );
}

#[test]
fn get_follows_exact_evidence_and_both_link_directions_after_restart() {
    use palimpsest::Record;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("one").unwrap();
    let mut original = report("msg1", "Friday");
    original.occurred_at = Some(123);
    let a = ns.observe(original, None).unwrap();
    let first = ns.derive("plan", claim("Ship Friday", &[&a])).unwrap();
    let b = ns.observe(report("msg2", "Monday"), Some(&a)).unwrap();
    let last = ns
        .revise(
            "plan",
            std::slice::from_ref(&first),
            claim("Ship Monday", &[&b]),
        )
        .unwrap();
    drop(store);

    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let ns = store.namespace("one").unwrap();
    let prev = ns.explain(&first).unwrap();
    let Record::Observation {
        id,
        report,
        recorded_at,
        corrects,
        corrected_by,
        ..
    } = ns.get(&prev.claim.premises[0]).unwrap()
    else {
        panic!("expected original report")
    };
    assert_eq!(id, a);
    assert_eq!(report.text, "Friday");
    assert_eq!(report.origin, "msg1");
    assert_eq!(report.reported_by, "dispatcher");
    assert_eq!(report.occurred_at, Some(123));
    assert!(recorded_at > 123.);
    assert!(corrects.is_empty());
    assert_eq!(corrected_by, [b.as_str()]);
    let Record::Observation {
        report,
        corrects,
        corrected_by,
        ..
    } = ns.get(&corrected_by[0]).unwrap()
    else {
        panic!("expected correction")
    };
    assert_eq!(report.text, "Monday");
    assert_eq!(corrects, [a.as_str()]);
    assert!(corrected_by.is_empty());
    let Record::Claim {
        id,
        key,
        claim,
        current,
        supersedes,
        superseded_by,
        ..
    } = ns.get(&first).unwrap()
    else {
        panic!("expected historical claim")
    };
    assert_eq!(id, first);
    assert_eq!(key, "plan");
    assert_eq!(claim.premises, [a]);
    assert_eq!(claim.assessment, Assessment::Unassessed);
    assert!(!current);
    assert!(supersedes.is_empty());
    assert_eq!(superseded_by, [last.as_str()]);
    let Record::Claim {
        current,
        supersedes,
        superseded_by,
        claim,
        ..
    } = ns.get(&last).unwrap()
    else {
        panic!("expected current claim")
    };
    assert!(current);
    assert_eq!(claim.premises, [b]);
    assert_eq!(supersedes, [first]);
    assert!(superseded_by.is_empty());
}

#[test]
fn discovery_agrees_with_resolve_for_competing_and_historical_only_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("one").unwrap();
    let a = ns.observe(report("msg1", "A"), None).unwrap();
    let b = ns.observe(report("msg2", "B"), Some(&a)).unwrap();
    let old = ns.derive("archived", claim("A", &[&a])).unwrap();
    let new = ns.revise("archived", &[old], claim("B", &[&b])).unwrap();
    let second = ns.derive("current", claim("Signal", &[&a])).unwrap();
    drop(store);

    // Simulate an imported store with a renamed successor and two heads.
    // The local writer normally prevents these shapes.
    {
        let path = dir.path().join("memory.db");
        let db =
            yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        db.conn()
            .execute(
                "UPDATE memories SET fact_key = 'current',
                 metadata = json_set(metadata, '$.fact_key', 'current') WHERE rid = ?1",
                [&new],
            )
            .unwrap();
    }
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("one").unwrap();
    assert!(ns.resolve("archived").unwrap().is_empty());
    assert_eq!(ns.resolve("current").unwrap().len(), 2);
    // Both heads share a key. Only one cites the original premise.
    let affected = ns.impact(&a).unwrap();
    assert!(affected.complete);
    assert_eq!(affected.dependents.len(), 1);
    assert_eq!(affected.dependents[0].id, second);
    assert_eq!(affected.dependents[0].key, "current");
    let page = ns.discover("", None, 1).unwrap();
    assert_eq!(page.next_after, None);
    assert_eq!(page.keys.len(), 1);
    let only = &page.keys[0];
    assert_eq!(only.key, "current");
    assert_eq!(only.head_count, 2);
    assert!(only.needs_review);
    assert!(only.description.is_none());

    let page = ns.timeline(None, None, None, 10).unwrap();
    let matches: Vec<_> = page
        .hits
        .iter()
        .filter_map(|entry| match &entry.hit {
            RecallHit::Claim {
                matched_id,
                versions,
                ..
            } => {
                assert_eq!(versions.len(), 2);
                Some(matched_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(matches.len(), 2);
    assert!(matches.contains(&&second) && matches.contains(&&new));
    let page = ns.recall("Signal", 1, None).unwrap();
    let [
        RecallHit::Claim {
            key,
            matched_id,
            versions,
            ..
        },
    ] = page.hits.as_slice()
    else {
        panic!("{page:?}");
    };
    assert_eq!(key, "current");
    assert_eq!(matched_id, &second);
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().any(|v| v.id == second && v.needs_review));
    assert!(versions.iter().any(|v| v.id == new && !v.needs_review));
}

#[test]
fn lexical_recall_finds_excerpts_and_preserves_corrections_and_assessments() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("dispatch").unwrap();
    let text = format!("{}Départ Friday.", "background ".repeat(80));
    let source = ns.observe(report("msg1", &text), None).unwrap();
    let mut first = claim("Freight by Friday", &[&source]);
    first.assessment = Assessment::Assessed {
        confidence: Confidence::Tentative,
        basis: vec![Basis::Inference],
        rationale: "Unconfirmed schedule".into(),
    };
    let before = first.assessment.clone();
    let old = ns.derive("schedule", first).unwrap();
    let correction = ns
        .observe(report("msg2", "Due Monday"), Some(&source))
        .unwrap();
    for _ in 0..2 {
        let page = ns.recall("When is FREIGHT due?", 5, None).unwrap();
        assert_eq!(page.namespace, "dispatch");
        assert_eq!(page.mode, RecallMode::Lexical);
        assert!(page.hits.iter().any(|h| matches!(h, RecallHit::Claim {key, versions, matched_id,..}
            if key == "schedule" && matched_id == &old && versions.len() == 1 && versions[0].needs_review)));
        assert_eq!(ns.resolve("schedule").unwrap()[0].claim.assessment, before);
    }
    let revised = ns
        .revise(
            "schedule",
            &[old],
            claim("Freight by Monday", &[&correction]),
        )
        .unwrap();
    let page = ns.recall("FRIDAY OR \"départ\" -(*", 5, None).unwrap();
    let [
        RecallHit::Observation {
            id,
            excerpt,
            origin: Some(origin),
            reported_by: Some(reporter),
            reason: RecallReason::TermMatch,
            needs_review: true,
            corrected_by,
            ..
        },
    ] = page.hits.as_slice()
    else {
        panic!("{page:?}");
    };
    assert_eq!(id, &source);
    assert_eq!(origin, "msg1");
    assert_eq!(reporter, "dispatcher");
    assert!(excerpt.contains("Départ Friday"));
    assert!(excerpt.chars().count() <= 240);
    assert_eq!(corrected_by, &[correction]);
    let page = ns.recall("freight", 5, None).unwrap();
    assert!(
        matches!(page.hits.as_slice(), [RecallHit::Claim { matched_id, versions, .. }]
        if matched_id == &revised && versions.len()==1 && !versions[0].needs_review)
    );
    assert!(
        store
            .namespace("other")
            .unwrap()
            .recall("freight Friday", 1, None)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn recall_validates_requests_and_keeps_model_free_search_literal() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("one").unwrap();
    assert!(ns.recall("unknown", 1, None).unwrap().hits.is_empty());
    ns.observe(report("msg1", "Departure"), None).unwrap();
    for q in ["missing", "!?*", "OR NOT NEAR", "dep*"] {
        assert!(ns.recall(q, 20, None).unwrap().hits.is_empty());
    }
    for q in [
        "   ",
        "a\0b",
        &"a".repeat(4097),
        &(0..65).map(|i| i.to_string()).collect::<Vec<_>>().join(" "),
    ] {
        assert!(matches!(ns.recall(q, 1, None), Err(Error::Invalid(_))));
    }
    for limit in [0, 21, usize::MAX] {
        assert!(matches!(
            ns.recall("departure", limit, None),
            Err(Error::Invalid(_))
        ));
    }
    assert!(matches!(
        ns.recall("departure", 5, Some(RecallMode::Semantic)),
        Err(Error::Embedding(_))
    ));
}

fn semantic_encoder() -> impl palimpsest::embedding::Embedder {
    use palimpsest::embedding::{DIM, Embedder, Role, Space};
    struct Encoder;
    impl Embedder for Encoder {
        fn space(&self) -> Space {
            Space {
                provider: "fixture",
                ..Hashed.space()
            }
        }

        fn encode(&mut self, role: Role, text: &str) -> Result<Vec<f32>, Error> {
            let mut values = vec![0.; DIM];
            let matches = matches!(
                (role, text),
                (Role::Query, "When is the cutoff?") | (Role::Passage, "Delivery by noon")
            );
            if (role, text) == (Role::Passage, "No deadline") {
                values[0] = -1.;
            } else {
                values[usize::from(!matches)] = 1.;
            }
            Ok(values)
        }
    }
    Encoder
}

#[test]
fn semantic_recall_uses_query_role_and_skips_reinforcement() {
    use palimpsest::embedding::DIM;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), semantic_encoder()).unwrap();
    store
        .namespace("other")
        .unwrap()
        .observe(report("msg0", "Delivery by noon"), None)
        .unwrap();
    let mut ns = store.namespace("one").unwrap();
    let query = "When is the cutoff?";
    assert!(ns.recall(query, 1, None).unwrap().hits.is_empty());
    let source = ns.observe(report("msg1", "Weather"), None).unwrap();
    let id = ns
        .derive("deadline", claim("Delivery by noon", &[&source]))
        .unwrap();
    for _ in 0..2 {
        let page = ns.recall(query, 5, None).unwrap();
        assert_eq!(page.mode, RecallMode::Semantic);
        assert!(
            matches!(page.hits.as_slice(), [RecallHit::Claim { matched_id, reason: RecallReason::VectorMatch {similarity}, .. }]
            if matched_id == &id && *similarity > 0.99),
            "{page:?}"
        );
    }
    assert!(
        ns.recall(query, 5, Some(RecallMode::Lexical))
            .unwrap()
            .hits
            .is_empty()
    );
    drop(store);
    let path = dir.path().join("memory.db");
    let db = yantrikdb::YantrikDB::new(path.to_str().unwrap(), DIM).unwrap();
    let accesses: i64 = db
        .conn()
        .query_row("SELECT SUM(access_count) FROM memories", [], |r| r.get(0))
        .unwrap();
    assert_eq!(accesses, 0);
}

#[test]
fn score_only_compares_exact_versions_and_keeps_nonpositive_matches() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), semantic_encoder()).unwrap();
    let other = store
        .namespace("other")
        .unwrap()
        .observe(report("msg0", "Delivery by noon"), None)
        .unwrap();
    let mut ns = store.namespace("one").unwrap();
    let source = ns.observe(report("msg1", "Weather"), None).unwrap();
    let old = ns
        .derive("deadline", claim("No deadline", &[&source]))
        .unwrap();
    let new = ns
        .revise(
            "deadline",
            std::slice::from_ref(&old),
            claim("Delivery by noon", &[&source]),
        )
        .unwrap();
    let query = " When is the cutoff? ";
    let ids = [
        old.clone(),
        other.clone(),
        new.clone(),
        old.clone(),
        "absent".into(),
        source.clone(),
        other.clone(),
    ];
    let expected = serde_json::json!({
        "namespace":"one", "generation":0, "complete":false,
        "scores":[{"id":old,"similarity":-1.0},{"id":new,"similarity":1.0},{"id":source,"similarity":0.0}],
        "unavailable_ids":[other,"absent"]
    });
    for _ in 0..2 {
        assert_eq!(
            serde_json::to_value(ns.score(query, &ids).unwrap()).unwrap(),
            expected
        );
        ns.observe(report("msg2", "Delivery by noon"), None)
            .unwrap();
    }
    let full = ns.score(query, &[source.clone(), source]).unwrap();
    assert!(full.complete && full.unavailable_ids.is_empty());
    assert_eq!(full.scores.len(), 1);
    let missing = ns.score(query, &[other]).unwrap();
    assert!(!missing.complete && missing.scores.is_empty());
}

#[test]
fn score_rejects_stale_vectors_even_when_dimensions_match() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), semantic_encoder()).unwrap();
    let id = store
        .namespace("one")
        .unwrap()
        .observe(report("msg1", "Weather"), None)
        .unwrap();
    drop(store);
    let path = dir.path().join("memory.db");
    for update in [
        "UPDATE memories SET embedding_generation = 1",
        "UPDATE memories SET embedding_generation = 0, embedding_model = 'obsolete'",
    ] {
        let db =
            yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        db.conn().execute(update, []).unwrap();
        drop(db);
        let mut store = Store::open(dir.path(), semantic_encoder()).unwrap();
        let mut ns = store.namespace("one").unwrap();
        assert!(matches!(
            ns.score("Weather", std::slice::from_ref(&id)),
            Err(Error::Embedding(_))
        ));
    }
}

#[test]
fn recall_leaves_oversized_source_labels_for_get() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let origin = "a".repeat(1024);
    let mut item = report(&origin, "Beacon");
    item.reported_by = "b".repeat(1025);
    let id = ns.observe(item, None).unwrap();
    let page = ns.recall("beacon", 1, None).unwrap();
    assert!(matches!(page.hits.as_slice(),
        [RecallHit::Observation { origin: Some(label), reported_by: None, .. }] if label == &origin));
    let palimpsest::Record::Observation { report, .. } = ns.get(&id).unwrap() else {
        panic!()
    };
    assert_eq!(report.reported_by, "b".repeat(1025));
}

#[test]
fn timeline_pages_by_recording_time_then_id_with_current_context() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let other = store
        .namespace("other")
        .unwrap()
        .observe(report("hidden", "Blue train"), None)
        .unwrap();
    let mut ns = store.namespace("dispatch").unwrap();
    let mut early = report("msg1", "Blue train on Friday");
    early.occurred_at = Some(999);
    let a = ns.observe(early, None).unwrap();
    let b = ns
        .observe(report("msg2", "Blue train on Monday"), None)
        .unwrap();
    ns.observe(report("msg3", "Blue cargo train"), None)
        .unwrap();
    let old = ns.derive("plan", claim("Blue train", &[&a])).unwrap();
    let new = ns
        .revise("plan", &[old], claim("Blue train revised", &[&b]))
        .unwrap();
    let fix = ns
        .observe(report("msg4", "Moved to Wednesday"), Some(&a))
        .unwrap();
    drop(store);
    {
        let path = dir.path().join("memory.db");
        let db =
            yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        db.conn().execute(
            "UPDATE memories SET created_at = CASE WHEN rid = ?1 THEN 30 WHEN rid = ?2 THEN 20 ELSE 10 END",
            [&fix, &new],
        ).unwrap();
    }
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("dispatch").unwrap();
    let page = ns.timeline(None, None, None, 1).unwrap();
    assert_eq!(page.next_after.as_ref(), Some(&fix));
    assert_eq!(page.hits[0].recorded_at, 30.);
    let query = Some("BLUE train");
    let page = ns.timeline(query, None, None, 1).unwrap();
    assert_eq!(page.next_after.as_ref(), Some(&new));
    assert!(
        matches!(&page.hits[0].hit, RecallHit::Claim { matched_id, reason: RecallReason::PhraseMatch, .. } if matched_id == &new)
    );
    let newer = ns
        .observe(report("msg5", "Blue train later"), None)
        .unwrap();
    let mut cursor = page.next_after;
    let mut expected = [&a, &b];
    expected.sort();
    for id in expected.into_iter().rev() {
        let page = ns.timeline(query, None, cursor.as_deref(), 1).unwrap();
        assert_eq!(page.hits.len(), 1);
        assert_eq!(page.hits[0].recorded_at, 10.);
        let RecallHit::Observation {
            id: actual,
            context,
            occurred_at,
            ..
        } = &page.hits[0].hit
        else {
            panic!()
        };
        assert_eq!(actual, id);
        assert_ne!(actual, &newer);
        if id == &a {
            assert_eq!(*occurred_at, Some(999));
            assert_eq!(context.items[0].id, fix);
        }
        cursor = page.next_after;
    }
    assert!(cursor.is_none());
    let before = ns.timeline(query, Some(20.), None, 5).unwrap();
    assert_eq!(before.hits.len(), 2);
    assert!(before.hits.iter().any(|e|matches!(&e.hit, RecallHit::Observation{context,..} if context.items.iter().any(|i| i.id==fix))));
    assert!(
        ns.timeline(None, Some(10.), None, 5)
            .unwrap()
            .hits
            .is_empty()
    );
    for input in ["OR", "train\" OR \"Blue", "!!!"] {
        assert!(
            ns.timeline(Some(input), None, None, 5)
                .unwrap()
                .hits
                .is_empty()
        );
    }
    for id in [&other, "unknown", ""] {
        assert!(matches!(
            ns.timeline(None, None, Some(id), 5),
            Err(Error::Invalid(_))
        ));
    }
    for time in [-1., f64::NAN, f64::INFINITY] {
        assert!(matches!(
            ns.timeline(None, Some(time), None, 5),
            Err(Error::Invalid(_))
        ));
    }
    for q in [" ", "x\0", &"q".repeat(4097)] {
        assert!(matches!(
            ns.timeline(Some(q), None, None, 5),
            Err(Error::Invalid(_))
        ));
    }
    for limit in [0, 21] {
        assert!(matches!(
            ns.timeline(None, None, None, limit),
            Err(Error::Invalid(_))
        ));
    }
}

#[test]
fn recall_includes_later_reports_outside_the_ranking_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("dispatch").unwrap();
    let a = ns
        .observe(report("msg1", "Zeppelin due Friday"), None)
        .unwrap();
    let b = ns
        .observe_with_links(report("msg2", "No delivery"), None, Some(&a), None)
        .unwrap();
    let page = ns.recall("Zeppelin", 1, None).unwrap();
    assert!(
        matches!(&page.hits[0],RecallHit::Observation {contradicts, needs_review:false,context,..}
        if contradicts == std::slice::from_ref(&b) && context.items[0].excerpt=="No delivery")
    );
    let c = ns.observe(report("msg3", "Due Monday"), Some(&a)).unwrap();
    let d = ns.observe(report("msg4", "Due Tuesday"), Some(&c)).unwrap();
    let first = ns.derive("plan", claim("Dispatch", &[&a])).unwrap();
    ns.derive("reminder", claim("Notification", &[&first]))
        .unwrap();
    let dispute = ns
        .observe_with_links(report("msg5", "Unconfirmed"), None, Some(&first), None)
        .unwrap();
    drop(store);
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("dispatch").unwrap();
    let page = ns.recall("Zeppelin", 1, None).unwrap();
    let RecallHit::Observation { context, .. } = &page.hits[0] else {
        panic!()
    };
    assert!(context.complete);
    assert_eq!(context.items.len(), 3);
    assert!(
        context
            .items
            .iter()
            .any(|i| i.id == d && i.from_id == c && i.excerpt == "Due Tuesday")
    );
    let page = ns.recall("Notification", 1, None).unwrap();
    let RecallHit::Claim { versions, .. } = &page.hits[0] else {
        panic!()
    };
    let evidence = &versions[0].context;
    assert_eq!(evidence.items.len(), 3);
    assert!(evidence.items.iter().any(|i| i.id == dispute
        && i.from_id == first
        && i.change == palimpsest::Change::Contradiction));
    assert!(evidence.items.iter().any(|i| i.id == d && i.from_id == c));
    ns.derive("summary", claim("Recap", &[&a, &c])).unwrap();
    let page = ns.recall("Recap", 1, None).unwrap();
    let RecallHit::Claim { versions, .. } = &page.hits[0] else {
        panic!()
    };
    assert_eq!(versions[0].context.items.len(), 2);
    let page = ns.recall("Unconfirmed", 1, None).unwrap();
    assert!(
        matches!(&page.hits[0], RecallHit::Observation{context,..} if context.items[0].current==Some(true))
    );
    let page = ns.recall("Monday", 1, None).unwrap();
    assert!(
        matches!(&page.hits[0], RecallHit::Observation{corrects,..} if corrects==std::slice::from_ref(&a))
    );
    for n in 4..=9 {
        ns.observe(report(&format!("update{n}"), "Updated"), Some(&a))
            .unwrap();
        if n >= 8 {
            let page = ns.recall("Zeppelin", 1, None).unwrap();
            let RecallHit::Observation { context, .. } = &page.hits[0] else {
                panic!()
            };
            assert_eq!(context.items.len(), 8);
            assert_eq!(context.complete, n == 8);
        }
    }
}

#[test]
fn context_keeps_supersession_separate_from_review_and_objections_from_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("plan").unwrap();
    let source = ns.observe(report("a", "Use a bike"), None).unwrap();
    let old = ns.derive("transport", claim("Cycle", &[&source])).unwrap();
    let plan = ns.derive("plan", claim("Hire a bike", &[&old])).unwrap();
    let update = ns.observe(report("b", "Use a van"), None).unwrap();
    let current = ns
        .revise(
            "transport",
            std::slice::from_ref(&old),
            claim("Drive", &[&update]),
        )
        .unwrap();
    let dispute = ns
        .observe_with_links(report("c", "Road closed"), None, Some(&current), None)
        .unwrap();
    let correction = ns
        .observe(report("d", "Only on Mondays"), Some(&dispute))
        .unwrap();
    let skip = ns
        .observe_with_links(report("e", "Related"), None, None, Some(&source))
        .unwrap();
    let roots = [plan.clone(), source.clone(), plan.clone()];
    let page = ns.context(&roots, 8192).unwrap();
    assert!(page.complete);
    assert_eq!(page.ids, [plan.clone(), source.clone()]);
    let items = serde_json::to_value(&page.items).unwrap();
    let items = items.as_array().unwrap();
    let item = |id: &str| items.iter().find(|item| item["id"] == id).unwrap();
    assert_eq!(items.len(), 7);
    assert_eq!(items[0]["id"], plan);
    assert_eq!(items[1]["id"], source);
    assert!(items.iter().all(|row| row["id"] != skip));
    assert_eq!(item(&old)["current"], false);
    assert_eq!(item(&old)["needs_review"], false);
    assert_eq!(item(&plan)["needs_review"], true);
    assert_eq!(
        item(&plan)["reasons"][0]["path"],
        serde_json::json!([plan, old, current])
    );
    assert_eq!(item(&current)["current"], true);
    assert_eq!(item(&current)["needs_review"], true);
    assert_eq!(item(&current)["origins"], serde_json::json!(["b"]));
    assert_eq!(item(&current)["contradicts"][0], dispute);
    assert_eq!(item(&correction)["corrects"][0], dispute);
    assert_eq!(item(&source)["report"]["reported_by"], "dispatcher");
    let expected = serde_json::to_vec(&page).unwrap();
    drop(store);
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let actual = store
        .namespace("plan")
        .unwrap()
        .context(&roots, 8192)
        .unwrap();
    assert_eq!(serde_json::to_vec(&actual).unwrap(), expected);
    assert!(matches!(
        store.namespace("other").unwrap().context(&roots, 8192),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn context_bounds_the_serialized_envelope_and_walks_past_oversized_reports() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("quoted \"namespace\"").unwrap();
    let old = ns
        .observe(report("ticket", &"🔎\n\"".repeat(300)), None)
        .unwrap();
    let next = ns.observe(report("ticket", "Room 2"), Some(&old)).unwrap();
    let last = ns.observe(report("ticket", "Room 3"), Some(&next)).unwrap();
    let other = ns
        .observe_with_links(report("ticket", "Room 4"), None, Some(&last), None)
        .unwrap();
    let ids = [old.clone()];
    let full = ns.context(&ids, 8192).unwrap();
    let bytes = serde_json::to_vec(&full).unwrap();
    let on_client: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let len = bytes
        .len()
        .max(serde_json::to_vec(&on_client).unwrap().len());
    assert!(ns.context(&ids, len).unwrap().complete);
    assert_eq!(full.items.len(), 4);
    for budget in [len - 1, 2000, 1024, 512, 256] {
        let partial = ns.context(&ids, budget).unwrap();
        assert!(!partial.complete && !partial.traversal_limited);
        assert_eq!(partial.items.len() + partial.over_budget, 4);
        assert!(serde_json::to_vec(&partial).unwrap().len() <= budget);
    }
    let partial = ns.context(&ids, 2000).unwrap();
    assert_eq!(partial.omitted_ids, ids);
    let rows = serde_json::to_value(partial.items).unwrap();
    assert_eq!(rows[0]["corrects"][0], old);
    assert_eq!(rows[1]["contradicts"][0], other);
    assert_eq!(ns.context(&[last], 8192).unwrap().items.len(), 4);
    for budget in [0, 1, 262145] {
        assert!(matches!(ns.context(&ids, budget), Err(Error::Invalid(_))));
    }
    assert!(ns.context(&[], 8192).is_err());
    assert!(ns.context(&vec![old.clone(); 21], 8192).is_err());
    assert!(ns.context(&[old, "unknown".into()], 8192).is_err());
}

#[test]
fn context_marks_a_bounded_walk_even_when_bytes_remain() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("chain").unwrap();
    let start = ns.observe(report("start", "zero"), None).unwrap();
    let mut last = start.clone();
    for n in 1..=64 {
        last = ns
            .observe(report("same", &n.to_string()), Some(&last))
            .unwrap();
    }
    let page = ns.context(&[start], 262144).unwrap();
    assert!(!page.complete && page.traversal_limited);
    assert_eq!(page.over_budget, 0);
    assert_eq!(page.omitted_ids, [last]);
}

#[test]
fn context_never_calls_an_unchecked_claim_clean() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("wide").unwrap();
    let sources: Vec<_> = (0..64)
        .map(|n| {
            ns.observe(report("station", &format!("Reading {n}")), None)
                .unwrap()
        })
        .collect();
    let ids: Vec<_> = sources.iter().map(String::as_str).collect();
    let all = ns.derive("readings", claim("Summary", &ids)).unwrap();
    let context = ns
        .context(&[all.clone(), sources[0].clone()], 8192)
        .unwrap();
    assert!(context.traversal_limited && !context.complete);
    assert_eq!(context.items.len(), 1);
    assert_eq!(context.omitted_ids, [all]);
}
