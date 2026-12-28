use palimpsest::embedding::Hashed;
use palimpsest::{Assessment, Claim, Error, Observation, Record, Store, VisibilityChange, Write};
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn private() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn report(text: &str) -> Observation {
    Observation {
        text: text.into(),
        origin: format!("bulletin/{text}"),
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

fn apply(
    operation: fn(&Path, &str, &str, Option<&str>) -> Result<VisibilityChange, Error>,
    dir: &Path,
    id: &str,
    affected: usize,
) -> String {
    let preview = operation(dir, "west", id, None).unwrap();
    assert!(!preview.applied && !preview.token.is_empty());
    assert_eq!(preview.affected, affected);
    let confirm = || operation(dir, "west", id, Some(&preview.token)).unwrap();
    let result = confirm();
    assert!(result.applied);
    assert_eq!(result.affected, affected);
    confirm(); // A response lost after commit must be safe to retry.
    preview.token
}

#[test]
fn shared_dependents_require_both_roots_in_either_recovery_order() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let station = west.observe(report("Station map"), None).unwrap();
    let train = west
        .observe_with_links(report("Express at noon"), None, None, Some(&station))
        .unwrap();
    let bus = west
        .observe_with_links(report("Bus at one"), None, None, Some(&train))
        .unwrap();
    let plan = west
        .derive("transfer", claim("Express to bus", &[&train, &bus]))
        .unwrap();
    let child = west
        .derive("tickets", claim("Book both tickets", &[&plan]))
        .unwrap();
    let fix = west
        .observe_with_links(report("Express at two"), Some(&train), Some(&station), None)
        .unwrap();
    let dispute = west
        .observe_with_links(report("Transfer impossible"), None, Some(&plan), None)
        .unwrap();
    let mut east = store.namespace("east").unwrap();
    let other = east.observe(report("Express at noon"), None).unwrap();
    let other_plan = east
        .derive("transfer", claim("Express to ferry", &[&other]))
        .unwrap();
    drop(store);
    assert!(Store::forget(dir, "east", &train, None).is_err());

    for train_first in [true, false] {
        apply(Store::forget, dir, &train, 5);
        let mut store = Store::open(dir, Hashed).unwrap();
        let east = store.namespace("east").unwrap();
        assert_eq!(east.resolve("transfer").unwrap()[0].id, other_plan);
        let mut west = store.namespace("west").unwrap();
        for id in [&train, &plan, &child, &fix, &dispute] {
            assert!(matches!(west.get(id), Err(Error::Invalid(_))));
        }
        assert!(west.explain(&child).is_err());
        assert!(west.impact(&train).is_err());
        assert!(west.context(std::slice::from_ref(&plan), 8192).is_err());
        assert!(west.timeline(None, None, Some(&train), 1).is_err());
        assert!(west.derive("invalid", claim("Book", &[&train])).is_err());
        assert!(west.observe(report("Later"), Some(&train)).is_err());
        assert!(west.resolve("transfer").unwrap().is_empty());
        assert!(west.discover("", None, 1).unwrap().keys.is_empty());
        assert!(
            west.recall("Express tickets transfer", 10, None)
                .unwrap()
                .hits
                .is_empty()
        );
        let timeline = west.timeline(None, None, None, 2).unwrap();
        assert_eq!(timeline.hits.len(), 2);
        assert!(timeline.next_after.is_none());
        let review = west.review(None, None, 2).unwrap();
        assert!(review.candidates.is_empty() && review.incomplete_ids.is_empty());
        assert!(review.next_after.is_none());
        let impact = west.impact(&bus).unwrap();
        assert!(impact.complete && impact.dependents.is_empty());
        let context = west.context(&[station.clone(), bus.clone()], 8192).unwrap();
        assert!(context.complete && context.items.len() == 2);
        let views = json!([
            west.get(&station).unwrap(),
            west.get(&bus).unwrap(),
            timeline,
            context,
            west.recall("Station", 1, None).unwrap()
        ])
        .to_string();
        for marker in [&train, &fix, &plan, &child, &dispute] {
            assert!(!views.contains(marker));
        }
        drop(store);

        apply(Store::forget, dir, &bus, 1);
        let (first, last, count) = if train_first {
            (&train, &bus, 2)
        } else {
            (&bus, &train, 1)
        };
        apply(Store::recover, dir, first, count);
        let mut store = Store::open(dir, Hashed).unwrap();
        let west = store.namespace("west").unwrap();
        assert!(west.get(first).is_ok() && west.get(last).is_err());
        assert!(west.get(&plan).is_err() && west.get(&dispute).is_err());
        assert!(west.impact(first).unwrap().dependents.is_empty());
        drop(store);

        apply(Store::recover, dir, last, 6 - count);
        let mut store = Store::open(dir, Hashed).unwrap();
        let west = store.namespace("west").unwrap();
        assert_eq!(west.explain(&child).unwrap().reasons.len(), 2);
        assert_eq!(west.impact(&train).unwrap().dependents.len(), 2);
        assert!(
            matches!(west.get(&train).unwrap(), Record::Observation { related_to, related_from, .. }
            if related_to == [station.as_str()] && related_from == [bus.as_str()])
        );
    }
}

#[test]
fn hiding_a_head_never_promotes_its_predecessor_or_replays_a_hidden_write() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let evidence = west.observe(report("Track closed"), None).unwrap();
    let old = west.derive("route", claim("Detour", &[&evidence])).unwrap();
    let reminder = west
        .derive("check", claim("Check detour", &[&old]))
        .unwrap();
    let revision = |text| Write::Revise {
        key: "route".into(),
        expected: vec![old.clone()],
        claim: claim(text, &[&evidence]),
    };
    let head = west.write_once("update", revision("Cancel")).unwrap();
    drop(store);

    apply(Store::forget, dir, &head, 3);
    // An additional root can already be suppressed by the first one.
    apply(Store::forget, dir, &reminder, 0);
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    assert!(west.resolve("route").unwrap().is_empty());
    assert!(west.history(&head).is_err());
    assert!(west.get(&old).is_err() && west.get(&reminder).is_err());
    assert!(
        west.recall("detour cancel", 5, None)
            .unwrap()
            .hits
            .is_empty()
    );
    for text in ["Cancel", "Different payload"] {
        assert!(matches!(
            west.write_once("update", revision(text)),
            Err(Error::RequestMismatch)
        ));
    }
    assert!(matches!(
        west.write_once("new-request", revision("No train")),
        Err(Error::Conflict { actual }) if actual.is_empty()
    ));
    let replacement = west
        .derive("route", claim("Take a cab", &[&evidence]))
        .unwrap();
    assert_eq!(west.resolve("route").unwrap()[0].id, replacement);
    drop(store);

    apply(Store::recover, dir, &head, 2);
    apply(Store::recover, dir, &reminder, 1);
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    assert_eq!(west.write_once("update", revision("Cancel")).unwrap(), head);
    let heads = west.resolve("route").unwrap();
    assert_eq!(heads.len(), 2);
    assert!(heads.iter().any(|entry| entry.id == head));
    assert!(heads.iter().any(|entry| entry.id == replacement));
    assert!(west.explain(&reminder).unwrap().needs_review);
}

#[test]
fn recovery_rejoins_history_after_a_revision_but_export_leaves_it_behind() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let fresh = west.observe(report("Bus confirmed"), None).unwrap();
    let original = || Write::Observe {
        report: report("Ferry cancelled"),
        correction: None,
        contradicts: None,
        related_to: Some(fresh.clone()),
    };
    let root = west.write_once("ferry-report", original()).unwrap();
    let old = west
        .derive("route", claim("Avoid ferry", &[&root]))
        .unwrap();
    let current = west
        .revise(
            "route",
            std::slice::from_ref(&old),
            claim("Take bus", &[&fresh]),
        )
        .unwrap();
    drop(store);

    let token = apply(Store::forget, dir, &root, 2);
    let mut store = Store::open(dir, Hashed).unwrap();
    assert!(store.passage("west", &root).is_err());
    assert!(store.passage("west", &old).is_err());
    let mut west = store.namespace("west").unwrap();
    assert!(matches!(
        west.write_once("ferry-report", original()),
        Err(Error::RequestMismatch)
    ));
    assert_eq!(west.history(&current).unwrap(), [current.as_str()]);
    let latest = west
        .revise(
            "route",
            std::slice::from_ref(&current),
            claim("Take early bus", &[&fresh]),
        )
        .unwrap();
    drop(store);

    let work = private();
    let archive = work.path().join("archive");
    let dest = work.path().join("restored");
    assert_eq!(Store::export_snapshot(dir, &archive).unwrap(), 3);
    let bytes = fs::read_to_string(&archive).unwrap();
    for marker in [&root, &old, &token, "ferry", "Ferry"] {
        assert!(!bytes.contains(marker));
    }
    assert_eq!(Store::restore_snapshot(&archive, &dest, Hashed).unwrap(), 3);
    assert!(Store::recover(&dest, "west", &root, None).is_err());
    let mut restored = Store::open(&dest, Hashed).unwrap();
    let west = restored.namespace("west").unwrap();
    assert_eq!(
        west.history(&latest).unwrap(),
        [latest.as_str(), current.as_str()]
    );
    assert_eq!(west.resolve("route").unwrap()[0].id, latest);
    assert!(west.get(&root).is_err());

    apply(Store::recover, dir, &root, 2);
    let mut store = Store::open(dir, Hashed).unwrap();
    assert!(store.passage("west", &root).is_ok());
    let mut west = store.namespace("west").unwrap();
    assert_eq!(west.write_once("ferry-report", original()).unwrap(), root);
    assert_eq!(west.resolve("route").unwrap()[0].id, latest);
    assert_eq!(
        west.history(&latest).unwrap(),
        [latest.as_str(), current.as_str(), old.as_str()]
    );
    assert!(matches!(
        west.get(&old),
        Ok(Record::Claim { current: false, .. })
    ));
}

#[test]
fn a_hidden_summary_no_longer_covers_two_related_reports() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let harbor = west.observe(report("Harbor closed"), None).unwrap();
    let bridge = west
        .observe_with_links(report("Bridge open"), None, None, Some(&harbor))
        .unwrap();
    let plan = west
        .derive("route", claim("Use bridge", &[&harbor, &bridge]))
        .unwrap();
    assert!(west.review(None, None, 10).unwrap().candidates.is_empty());
    drop(store);

    // Both reports would hide two records. Equal counts cannot authorize another root.
    let preview = Store::forget(dir, "west", &harbor, None).unwrap();
    assert_eq!(preview.affected, 2);
    assert!(Store::forget(dir, "west", &bridge, Some(&preview.token)).is_err());

    apply(Store::forget, dir, &harbor, 2);
    apply(Store::forget, dir, &plan, 0);
    assert!(Store::forget(dir, "west", &plan, None).is_err());
    apply(Store::recover, dir, &harbor, 1);
    assert!(Store::recover(dir, "west", &harbor, None).is_err());
    apply(Store::recover, dir, &plan, 1);

    let token = apply(Store::forget, dir, &plan, 1);
    assert!(Store::recover(dir, "west", &plan, Some(&token)).is_err());
    let mut store = Store::open(dir, Hashed).unwrap();
    let west = store.namespace("west").unwrap();
    let review = west.review(None, None, 2).unwrap();
    assert_eq!(review.candidates.len(), 1);
    let candidate = &review.candidates[0];
    assert_eq!(candidate.id, harbor);
    assert_eq!(candidate.origin_count, 2);
    assert_eq!(
        json!(candidate.reasons),
        json!([{"code":"unsummarized","related_ids":[bridge]}])
    );
    drop(store);

    apply(Store::recover, dir, &plan, 1);
    assert!(Store::forget(dir, "west", &plan, Some(&token)).is_err());
}

#[test]
fn suppressing_a_target_reserves_the_receipt_without_confirming_a_guess() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    let a = west.observe(report("Report one"), None).unwrap();
    let b = west.observe(report("Report two"), None).unwrap();
    let link = |id: &str| Write::Observe {
        report: report("Schedule"),
        correction: None,
        contradicts: None,
        related_to: Some(id.into()),
    };
    let visible = west.write_once("schedule", link(&a)).unwrap();
    let independent = west.write_once("unrelated", link(&b)).unwrap();
    drop(store);
    apply(Store::forget, dir, &a, 1);
    let mut store = Store::open(dir, Hashed).unwrap();
    let mut west = store.namespace("west").unwrap();
    assert!(
        matches!(west.get(&visible), Ok(Record::Observation { related_to, .. }) if related_to.is_empty())
    );
    for guess in [&a, &b] {
        assert!(matches!(
            west.write_once("schedule", link(guess)),
            Err(Error::RequestMismatch)
        ));
    }
    assert_eq!(west.write_once("unrelated", link(&b)).unwrap(), independent);
    drop(store);
    let work = private();
    let archive = work.path().join("archive");
    assert_eq!(Store::export_snapshot(dir, &archive).unwrap(), 3);
    let data = fs::read_to_string(archive).unwrap();
    assert!(!data.contains(&a) && !data.contains("schedule"));
    assert!(data.contains("unrelated"));
    apply(Store::recover, dir, &a, 1);
    let mut store = Store::open(dir, Hashed).unwrap();
    assert_eq!(
        store
            .namespace("west")
            .unwrap()
            .write_once("schedule", link(&a))
            .unwrap(),
        visible
    );
}

#[test]
fn damaged_visibility_metadata_cannot_open_an_unfiltered_reader() {
    let source = private();
    let dir = source.path();
    let mut store = Store::open(dir, Hashed).unwrap();
    let root = store
        .namespace("west")
        .unwrap()
        .observe(report("Trip"), None)
        .unwrap();
    drop(store);
    apply(Store::forget, dir, &root, 1);
    {
        let path = dir.join("memory.db");
        let db =
            yantrikdb::YantrikDB::new(path.to_str().unwrap(), palimpsest::embedding::DIM).unwrap();
        assert_eq!(
            db.conn()
                .execute(
                    "UPDATE meta SET value = value || 'x' WHERE key='palimpsest.visibility.v1'",
                    []
                )
                .unwrap(),
            1
        );
    }
    assert!(matches!(
        Store::open(dir, Hashed),
        Err(Error::IncompatibleStore)
    ));
    assert!(matches!(
        Store::reindex(dir, Hashed),
        Err(Error::IncompatibleStore)
    ));
    let work = private();
    let file = work.path().join("snapshot");
    assert!(matches!(
        Store::export_snapshot(dir, &file),
        Err(Error::IncompatibleStore)
    ));
    assert!(!file.exists());
    assert!(matches!(
        Store::recover(dir, "west", &root, None),
        Err(Error::IncompatibleStore)
    ));
}
