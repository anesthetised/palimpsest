use super::{cli, mcp, owner};
use serde_json::{Value, json};
use std::path::Path;

const QUESTION: &str = "How should we send Rowan routine project updates now? \
    Please look up the original reports one at a time. For each, cite its exact origin and who \
    said what. Explain what we first thought, what was corrected, what changed later and what \
    remains uncertain.";

fn seed(path: &Path) -> Vec<Value> {
    let write = |op, data: Value| {
        let reply = cli(path, op, &data);
        assert!(reply["ok"]["id"].is_string(), "{reply}");
        reply["ok"]["id"].clone()
    };
    let report = |origin: &str, by: &str, text: &str, correction: Option<&Value>| {
        let data = json!({"request_id":origin, "correction":correction,
            "report":{"origin":origin, "reported_by":by, "text":text}});
        write("observe", data)
    };
    let claim = |key: &str,
                 request: &str,
                 source: &Value,
                 previous: Option<&Value>,
                 text: &str,
                 confidence: &str,
                 rationale: &str| {
        let mut data = json!({"request_id":request, "key":key, "claim":{
            "author":"coordinator", "text":text, "premises":[source],
            "assessment":{"assessed":{"confidence":confidence,
                "basis":["direct_statement"],"rationale":rationale}}}});
        let op = if let Some(id) = previous {
            data["expected"] = json!([id]);
            "revise"
        } else {
            "derive"
        };
        write(op, data)
    };

    let key = "dispatch/routine";
    let first = report(
        "note-17",
        "scribe",
        "Rowan wants routine project updates by phone.",
        None,
    );
    let initial = claim(
        key,
        "a",
        &first,
        None,
        "Call Rowan with routine project updates.",
        "tentative",
        "Only the meeting notes mention this.",
    );
    let correction = report(
        "note-23",
        "scribe",
        "I transcribed Rowan's request incorrectly. The requested channel was email. Phone calls were for a different team.",
        Some(&first),
    );
    let revised = claim(
        key,
        "b",
        &correction,
        Some(&initial),
        "Email Rowan routine project updates.",
        "supported",
        "The scribe checked the transcript.",
    );
    let change = report(
        "note-41",
        "Rowan",
        "Starting today, please put my routine project updates in the team chat instead of email. I haven't decided on a frequency.",
        None,
    );
    let current = claim(
        key,
        "c",
        &change,
        Some(&revised),
        "Post Rowan's routine project updates in team chat.",
        "supported",
        "Rowan explicitly requested the new channel.",
    );
    let other = report(
        "note-53",
        "Rowan",
        "Email my travel receipts every Friday.",
        None,
    );
    let unrelated = claim(
        "dispatch/expenses",
        "d",
        &other,
        None,
        "Email Rowan travel receipts on Fridays.",
        "supported",
        "Explicit instruction for receipts.",
    );
    vec![initial, revised, current, unrelated]
}

fn run_twice(mut read: impl FnMut(&Path, &str)) {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    let first = owner(path);
    let ids = seed(path);
    let snapshot = || {
        ids.iter()
            .map(|id| {
                let record = cli(path, "get", id)["ok"]["record"].clone();
                assert!(record["claim"]["assessment"]["assessed"].is_object());
                record
            })
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    read(path, QUESTION);
    assert_eq!(snapshot(), before);
    drop(first);
    let _second = owner(path);
    assert_eq!(snapshot(), before);
    read(path, QUESTION);
    assert_eq!(snapshot(), before);
}

fn tools(path: &Path) -> impl FnMut(&str, Value) -> Value {
    let mut rpc = mcp(path);
    let mut seq = 1;
    move |name, arguments| {
        seq += 1;
        let response = rpc(
            seq,
            "tools/call",
            json!({"name":name, "arguments":arguments}),
        );
        assert_ne!(response["isError"], true, "{response}");
        response["structuredContent"].clone()
    }
}

#[test]
fn fresh_session_follows_evidence_across_restart() {
    run_twice(|path, question| {
        let mut call = tools(path);
        let page = call("recall", json!({"query":question}));
        let hit = page["hits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|hit| {
                hit["versions"][0]["excerpt"]
                    .as_str()
                    .is_some_and(|s| s.contains("routine project updates"))
            })
            .unwrap();
        let resolved = call("resolve", json!({"key":hit["key"]}));
        let [head] = resolved["versions"].as_array().unwrap().as_slice() else {
            panic!("expected one current version")
        };
        assert_eq!(head["needs_review"], false);
        let history = call("history", json!({"id":head["id"]}));
        let versions = history["versions"].as_array().unwrap();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0], head["id"]);
        let mut reports: Vec<Value> = Vec::new();
        for (i, id) in versions.iter().enumerate() {
            let item = call("get", json!({"id":id}));
            assert_eq!(item["record"]["current"], i == 0);
            let detail = call("explain", json!({"id":id}));
            let evidence = &detail["explanation"];
            let (origin, action) = [
                (
                    "note-41",
                    "Post Rowan's routine project updates in team chat.",
                ),
                ("note-23", "Email Rowan routine project updates."),
                ("note-17", "Call Rowan with routine project updates."),
            ][i];
            assert_eq!(evidence["claim"], item["record"]["claim"]);
            assert_eq!(evidence["claim"]["text"], action);
            assert_eq!(evidence["needs_review"], i == 2);
            assert_eq!(evidence["origins"], json!([origin]));
            let report = call("get", json!({"id":evidence["claim"]["premises"][0]}));
            let record = &report["record"];
            assert_eq!(record["report"]["origin"], origin);
            if i == 2 {
                assert_eq!(
                    evidence["reasons"],
                    json!([{"change":"correction", "path":[id, record["id"], reports[1]["id"]]}])
                );
            }
            reports.push(record.clone());
        }
        assert_eq!(reports[0]["corrects"], json!([]));
        assert!(
            reports[0]["report"]["text"]
                .as_str()
                .unwrap()
                .contains("haven't decided")
        );
        assert_eq!(reports[1]["corrects"], json!([reports[2]["id"]]));
        assert_eq!(reports[2]["corrected_by"], json!([reports[1]["id"]]));
    });
}

// Only the assertions can see IDs from an earlier session. The client
// rediscovers the reports and decisions from the question on each restart.
#[test]
fn correction_reaches_only_the_affected_decision_across_sessions() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let path = &dir.path().join("store");
    let (staff, guests) = {
        let _owner = owner(path);
        let mut call = tools(path);
        let mut record = |group: &str, origin: &str| {
            let source = call(
                "observe",
                json!({
                    "request_id":format!("report-{group}"),
                    "report":{"origin":origin, "reported_by":"venue manager",
                        "text":format!("Orchid {group} enter through the west gate.")}
                }),
            );
            let plan = call(
                "derive",
                json!({
                    "request_id":format!("route-{group}"), "key":format!("orchid.{group}"),
                    "claim":{"author":"desk", "assessment":"unassessed", "premises":[source["id"]],
                        "text":format!("Send Orchid {group} to the west gate.")}
                }),
            );
            plan["id"].clone()
        };
        (record("staff", "gate-17"), record("guests", "gate-18"))
    };

    let revised = {
        let _owner = owner(path);
        let mut call = tools(path);
        let results = call("recall", json!({"query":"Orchid staff"}));
        let original = results["hits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|hit| hit["origin"] == "gate-17")
            .unwrap();
        let source = &original["id"];
        let correction = call(
            "observe",
            json!({
                "request_id":"fix", "correction":source,
                "report":{"origin":"gate-23", "reported_by":"venue manager",
                    "text":"I gave you the wrong entrance for the crew. Use the north turnstile."}
            }),
        );
        let impact = call("impact", json!({"id":source}));
        assert_eq!(impact["complete"], true);
        let [affected] = impact["dependents"].as_array().unwrap().as_slice() else {
            panic!("expected only the staff decision to depend on this report")
        };
        assert_eq!(affected["id"], staff);
        let key = &affected["key"];
        let versions = call("resolve", json!({"key":key}));
        let [old] = versions["versions"].as_array().unwrap().as_slice() else {
            panic!("expected one current staff decision")
        };
        assert_eq!(old["needs_review"], true);
        assert_eq!(
            old["reasons"][0]["path"],
            json!([staff, source, correction["id"]])
        );
        let updated = call(
            "revise",
            json!({
                "request_id":"reroute", "key":key, "expected":[old["id"]],
                "claim":{"author":"desk", "assessment":"unassessed", "premises":[correction["id"]],
                    "text":"Send Orchid staff to the north turnstile."}
            }),
        );
        updated["id"].clone()
    };

    let _owner = owner(path);
    let mut call = tools(path);
    let hits = call(
        "recall",
        json!({"query":"Where should I direct Orchid staff and guests?"}),
    );
    let ids: Vec<_> = hits["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|hit| hit["versions"].as_array())
        .flatten()
        .map(|v| v["id"].clone())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&revised) && ids.contains(&guests));
    let evidence = call("context", json!({"ids":ids}));
    assert_eq!(evidence["complete"], true);
    let items = evidence["items"].as_array().unwrap();
    let record = |id: &Value| items.iter().find(|item| item["id"] == *id).unwrap();
    for (id, current, origin, entrance) in [
        (&staff, false, "gate-17", "west gate"),
        (&revised, true, "gate-23", "north turnstile"),
        (&guests, true, "gate-18", "west gate"),
    ] {
        let plan = record(id);
        assert_eq!(plan["current"], current);
        assert_eq!(plan["needs_review"], !current);
        assert_eq!(plan["origins"], json!([origin]));
        assert!(plan["claim"]["text"].as_str().unwrap().contains(entrance));
        let report = &record(&plan["claim"]["premises"][0])["report"];
        assert_eq!(report["origin"], origin);
        assert_eq!(report["reported_by"], "venue manager");
    }
    assert_eq!(record(&revised)["supersedes"], json!([staff]));
    let premise = |id: &Value| &record(id)["claim"]["premises"][0];
    assert_eq!(
        record(premise(&revised))["corrects"],
        json!([premise(&staff)])
    );
}

#[test]
#[ignore = "requires two independent agent sessions"]
fn fresh_agent_release_check() {
    run_twice(|path, question| {
        println!(
            "Host command: {} --store {} mcp",
            env!("CARGO_BIN_EXE_palimpsest"),
            path.display()
        );
        println!("Question: {question}");
        println!("Close the client after recording the answer, then type done.");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "done");
    });
}
