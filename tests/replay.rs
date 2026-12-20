use palimpsest::embedding::{DIM, Embedder, Hashed, Role, Space};
use palimpsest::{Assessment, Claim, Error, Observation, Store, Write};

fn report(text: &str) -> Write {
    Write::Observe {
        report: Observation {
            text: text.into(),
            origin: "message-1".into(),
            reported_by: "dispatch".into(),
            occurred_at: None,
        },
        correction: None,
        contradicts: None,
        related_to: None,
    }
}

fn claim(source: &str, text: &str) -> Claim {
    Claim {
        text: text.into(),
        author: "planner".into(),
        assessment: Assessment::Unassessed,
        premises: vec![source.into()],
    }
}

#[test]
fn replay_survives_restart_and_later_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let o = ns.write_once("request-1", report("Friday")).unwrap();
    let derive = || Write::Derive {
        key: "plan".into(),
        claim: claim(&o, "Friday"),
    };
    let c = ns.write_once("request-2", derive()).unwrap();
    let revise = || Write::Revise {
        key: "plan".into(),
        expected: vec![c.clone()],
        claim: claim(&o, "Friday noon"),
    };
    let v = ns.write_once("request-3", revise()).unwrap();
    let latest = ns
        .revise(
            "plan",
            std::slice::from_ref(&v),
            claim(&o, "Friday morning"),
        )
        .unwrap();
    drop(store);

    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    assert_eq!(ns.write_once("request-1", report("Friday")).unwrap(), o);
    assert_eq!(ns.write_once("request-2", derive()).unwrap(), c);
    assert_eq!(ns.write_once("request-3", revise()).unwrap(), v);
    assert_eq!(ns.history(&latest).unwrap(), [latest.clone(), v, c]);
    assert_eq!(ns.resolve("plan").unwrap()[0].id, latest);
}

#[test]
fn namespace_and_payload_define_replay_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), Hashed).unwrap();
    let mut a = store.namespace("a").unwrap();
    assert!(a.write_once("", report("X")).is_err());
    assert!(a.write_once("key", report("")).is_err());
    let first = a.write_once("key", report("X")).unwrap();
    assert!(matches!(
        a.write_once("key", report("Y")),
        Err(Error::RequestMismatch)
    ));
    assert!(matches!(
        a.write_once(
            "key",
            Write::Derive {
                key: "test".into(),
                claim: claim(&first, "X")
            }
        ),
        Err(Error::RequestMismatch)
    ));
    assert_eq!(a.write_once("key", report("X")).unwrap(), first);
    let mut b = store.namespace("b").unwrap();
    assert_ne!(b.write_once("key", report("X")).unwrap(), first);
}

struct Fixture {
    revision: &'static str,
    remaining: usize,
    crash: bool,
}

impl Embedder for Fixture {
    fn space(&self) -> Space {
        Space {
            provider: "fixture",
            revision: self.revision,
            preprocessing: "unit-vector",
            dimensions: DIM,
        }
    }

    fn encode(&mut self, role: Role, _: &str) -> Result<Vec<f32>, Error> {
        if self.remaining == 0 {
            if self.crash {
                // Simulate process loss without running Rust destructors.
                std::process::exit(42);
            }
            return Err(Error::Embedding("simulated failure"));
        }
        self.remaining -= 1;
        let mut v = vec![0.; DIM];
        v[usize::from(role == Role::Query)] = 1.;
        Ok(v)
    }
}

fn encoder(remaining: usize) -> Fixture {
    Fixture {
        revision: "v1",
        remaining,
        crash: false,
    }
}

#[test]
fn reindex_recovers_after_process_loss() {
    const CHILD: &str = "PALIMPSEST_REINDEX_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        Store::reindex(
            path.as_ref(),
            Fixture {
                crash: true,
                ..encoder(1)
            },
        )
        .unwrap();
        panic!("expected the second encode to interrupt reindex");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut store = Store::open(path, Hashed).unwrap();
    let mut ns = store.namespace("demo").unwrap();
    let id = ns.write_once("a", report("Friday")).unwrap();
    let derive = || Write::Derive {
        key: "plan".into(),
        claim: claim(&id, "Friday"),
    };
    let old = ns.write_once("b", derive()).unwrap();
    let new = ns
        .revise(
            "plan",
            std::slice::from_ref(&old),
            claim(&id, "Friday noon"),
        )
        .unwrap();
    let other = store
        .namespace("other")
        .unwrap()
        .write_once("a", report("Friday"))
        .unwrap();
    let hashed = store.passage("demo", &id).unwrap();
    assert!(matches!(Store::reindex(path, encoder(4)), Err(Error::Busy)));
    drop(store);
    assert!(Store::reindex(path, encoder(1)).is_err());
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env(CHILD, path)
        .args(["--exact", "reindex_recovers_after_process_loss"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    let before = Store::open(path, Hashed).unwrap();
    for (name, rid) in [("demo", &id), ("demo", &old), ("other", &other)] {
        let v = before.passage(name, rid).unwrap();
        assert!(v.similarity(&hashed).unwrap() > 0.999);
    }
    drop(before);
    assert_eq!(Store::reindex(path, encoder(4)).unwrap(), 4);
    assert!(matches!(
        Store::open(path, Hashed),
        Err(Error::Embedding(_))
    ));
    assert!(matches!(
        Store::open(
            path,
            Fixture {
                revision: "v2",
                ..encoder(1)
            }
        ),
        Err(Error::Embedding(_))
    ));
    let mut store = Store::open(path, encoder(2)).unwrap();
    let query = store.embed_query("Friday").unwrap();
    assert!(store.passage("demo", &other).is_err());
    for (name, rid) in [
        ("demo", &id),
        ("demo", &old),
        ("demo", &new),
        ("other", &other),
    ] {
        let passage = store.passage(name, rid).unwrap();
        assert!(passage.similarity(&hashed).is_err());
        assert_eq!(passage.similarity(&query).unwrap(), 0.);
    }
    let mut ns = store.namespace("demo").unwrap();
    // Exactly one inference remains for this entire selection, including an old version.
    let page = ns
        .score("Friday", &[old.clone(), id.clone(), new.clone()])
        .unwrap();
    assert_eq!(page.generation, 1);
    assert!(page.complete && page.scores.len() == 3);
    assert!(page.scores.iter().all(|score| score.similarity == 0.));
    // A replay must not require another inference.
    assert_eq!(ns.write_once("a", report("Friday")).unwrap(), id);
    assert_eq!(ns.write_once("b", derive()).unwrap(), old);
    assert_eq!(ns.explain(&old).unwrap().claim.premises, [id]);
    assert_eq!(ns.history(&new).unwrap(), [new, old]);
    assert!(ns.write_once("c", report("Monday")).is_err());
    drop(store);
    assert_eq!(Store::reindex(path, Hashed).unwrap(), 4);
}

#[test]
fn original_observation_receipts_keep_the_same_digest_input() {
    let old = r#"{"op":"observe","report":{"text":"Friday","origin":"message-1","reported_by":"dispatch","occurred_at":null},"correction":null}"#;
    let write: Write = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_string(&write).unwrap(), old);
}
