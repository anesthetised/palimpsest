//! Synthetic handoffs. The host sees the fixture. The reader only gets the
//! question, its assigned interface and results of its own calls.
use super::{initialized, mcp, owner};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[path = "decisions/reader.rs"]
mod reader;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    question: String,
    sessions: [Vec<Entry>; 2],
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Entry {
    Report {
        label: String,
        text: String,
        origin: String,
        by: String,
        correction: Option<String>,
        contradicts: Option<String>,
    },
    Decision {
        label: String,
        text: String,
        key: String,
        premises: Vec<String>,
        supersedes: Option<String>,
    },
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("decisions/cases.json")).unwrap()
}

#[derive(Default)]
struct Fixture {
    ids: BTreeMap<String, Value>,
    log: String,
}

// The same event produces an MCP operation and a line in the plain log.
// References in the log use entry numbers, never IDs or fixture labels.
fn seed(path: &Path, case: &Case) -> Fixture {
    let mut fixture = Fixture::default();
    let mut lines = BTreeMap::new();
    for (index, entries) in case.sessions.iter().enumerate() {
        let _owner = owner(path);
        let mut rpc = mcp(path);
        assert!(!entries.is_empty());
        for entry in entries {
            let n = fixture.ids.len() + 1;
            let ids = &fixture.ids;
            let (label, op, mut args, text) = match entry {
                Entry::Report {
                    label,
                    text,
                    origin,
                    by,
                    correction,
                    contradicts,
                } => {
                    let mut args = json!({"report":{"text":text,"origin":origin,"reported_by":by}});
                    let mut line = format!("Report from {by} ({origin}). {text}");
                    for (field, target, verb) in [
                        ("correction", correction, "Corrects"),
                        ("contradicts", contradicts, "Disputes"),
                    ] {
                        if let Some(target) = target {
                            args[field] = ids[target].clone();
                            line.push_str(&format!(" {verb} entry {}.", lines[target]));
                        }
                    }
                    (label, "observe", args, line)
                }
                Entry::Decision {
                    label,
                    text,
                    key,
                    premises,
                    supersedes,
                } => {
                    let sources: Vec<_> = premises.iter().map(|p| &ids[p]).collect();
                    let mut args = json!({"key":key,"claim":{"author":"planner","assessment":"unassessed","text":text,"premises":sources}});
                    let refs: Vec<_> = premises.iter().map(|p| lines[p]).collect();
                    let mut line =
                        format!("Planner decision {key} based on {refs:?}, unassessed. {text}");
                    let op = if let Some(previous) = supersedes {
                        args["expected"] = json!([ids[previous]]);
                        line.push_str(&format!(" Replaces entry {}.", lines[previous]));
                        "revise"
                    } else {
                        "derive"
                    };
                    (label, op, args, line)
                }
            };
            args["request_id"] = json!(format!("entry-{n}"));
            let reply = rpc(
                n as u64 + 1,
                "tools/call",
                json!({"name":op,"arguments":args}),
            );
            let id = &reply["structuredContent"]["id"];
            assert!(id.is_string(), "{reply}");
            assert!(fixture.ids.insert(label.clone(), id.clone()).is_none());
            lines.insert(label.clone(), n);
            fixture
                .log
                .push_str(&format!("{n}. Session {}. {text}\n", index + 1));
        }
    }
    fixture
}

// Independent observer, never sent to the reader. Include current membership
// as well as the exact versions, so a newly added record cannot go unnoticed.
fn inspect(path: &Path, fixture: &Fixture) -> Value {
    let _owner = owner(path);
    let mut rpc = mcp(path);
    let timeline = rpc(
        2,
        "tools/call",
        json!({"name":"timeline","arguments":{"limit":20}}),
    );
    let page = &timeline["structuredContent"];
    assert!(page["hits"].is_array() && page["next_after"].is_null());
    if fixture.ids.is_empty() {
        assert_eq!(page["hits"], json!([]));
        return Value::Null;
    }
    let ids: Vec<_> = fixture.ids.values().collect();
    let result = rpc(
        3,
        "tools/call",
        json!({"name":"context","arguments":{"ids":ids,"max_bytes":32768}}),
    );
    let graph = &result["structuredContent"];
    assert_eq!(graph["complete"], true);
    let items = graph["items"].as_array().unwrap();
    assert_eq!(items.len(), ids.len());
    let mut records = json!({});
    for (label, id) in &fixture.ids {
        records[label] = items.iter().find(|r| r["id"] == *id).unwrap().clone();
    }
    json!({"records":records,"page":page})
}

fn check_graph(case: &Case, graph: &Value) {
    let r = &graph["records"];
    assert_eq!(
        r.as_object().unwrap().len(),
        case.sessions.iter().map(Vec::len).sum::<usize>()
    );
    let id = |label: &str| &r[label]["id"];
    for entry in case.sessions.iter().flatten() {
        match entry {
            Entry::Report {
                label,
                text,
                origin,
                by,
                correction,
                contradicts,
            } => {
                let item = &r[label];
                assert_eq!(
                    item["report"],
                    json!({"origin":origin, "reported_by":by, "text":text, "occurred_at":null})
                );
                for (field, target) in [("corrects", correction), ("contradicts", contradicts)] {
                    if let Some(target) = target {
                        assert_eq!(item[field], json!([id(target)]));
                    } else {
                        assert!(item.get(field).is_none());
                    }
                }
            }
            Entry::Decision {
                label,
                key,
                text,
                premises,
                supersedes,
            } => {
                let item = &r[label];
                assert_eq!(item["key"], *key);
                assert_eq!(item["claim"]["text"], *text);
                assert_eq!(
                    item["claim"]["premises"],
                    json!(premises.iter().map(|p| id(p)).collect::<Vec<_>>())
                );
                if let Some(old) = supersedes {
                    assert_eq!(item["supersedes"], json!([id(old)]));
                    assert_eq!(r[old]["current"], false);
                }
            }
        }
    }
    match case.id.as_str() {
        "meadow" | "depot" => {
            assert_eq!(r["d"]["current"], true);
            assert_eq!(r["d"]["needs_review"], false);
            assert_eq!(r["b"]["needs_review"], case.id == "meadow");
            if case.id == "meadow" {
                let words = |label: &str| {
                    r[label]["report"]["text"]
                        .as_str()
                        .unwrap()
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|s| !s.is_empty())
                        .map(str::to_lowercase)
                        .collect::<std::collections::BTreeSet<_>>()
                };
                assert!(words("a").is_disjoint(&words("c")));
            }
        }
        "orchard" => {
            let origins = r["d"]["origins"].as_array().unwrap();
            assert_eq!(origins.len(), 2);
            assert!(
                origins.contains(&json!("field-27")) && origins.contains(&json!("farm-rule-8"))
            );
        }
        "bindery" => {
            assert_eq!(r["c"]["current"], true);
            assert_eq!(r["c"]["needs_review"], true);
            assert_eq!(r["e"]["needs_review"], false);
            let reasons = r["c"]["reasons"].as_array().unwrap();
            assert_eq!(reasons.len(), 2);
            for (change, end) in [("revision", "e"), ("contradiction", "f")] {
                assert!(
                    reasons.contains(&json!({"change":change,"path":[id("c"),id("b"),id(end)]}))
                );
            }
        }
        "marina" | "studio" => assert_eq!(graph["page"]["hits"].as_array().unwrap().len(), 3),
        _ => panic!("missing graph rubric"),
    }
}

#[test]
fn same_handoffs_reach_log_stock_and_guided_readers() {
    use reader::Arm::*;
    let cases = cases();
    assert_eq!(
        cases.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["meadow", "depot", "orchard", "bindery", "marina", "studio"]
    );
    for case in &cases {
        for (arm, name) in [(Log, "log"), (Stock, "stock"), (Skill, "skill")] {
            let mut step = 0;
            let audit = reader::trial(case, arm, false, |input| {
                step += 1;
                if step == 1 {
                    assert_eq!(input["question"], case.question);
                    assert_eq!(input["skill"].is_string(), arm == Skill);
                    if arm == Log {
                        assert!(input.get("tools").is_none());
                        for entry in case.sessions.iter().flatten() {
                            let text = match entry {
                                Entry::Report { text, .. } | Entry::Decision { text, .. } => text,
                            };
                            assert!(input["log"].as_str().unwrap().contains(text));
                        }
                    } else {
                        assert!(input.get("log").is_none());
                        assert!(input["instructions"].is_string() && input["tools"].is_array());
                        return json!({"name":"timeline","arguments":{"limit":20}});
                    }
                } else if step == 2 {
                    assert!(input["next_after"].is_null());
                    let ids: Vec<_> = input["hits"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|hit| hit.get("id").unwrap_or(&hit["matched_id"]))
                        .collect();
                    return json!({"name":"context","arguments":{"ids":ids}});
                } else {
                    assert_eq!(input["complete"], true);
                    assert_eq!(
                        input["items"].as_array().unwrap().len(),
                        case.sessions.iter().map(Vec::len).sum::<usize>()
                    );
                }
                json!({"action":"","answer":"","evidence":""})
            });
            assert_eq!(audit["unchanged"], true);
            assert_eq!(audit["writes_attempted"], 0);
            assert_eq!(audit["calls"], if arm == Log { 0 } else { 2 });
            assert!(audit["final"].is_object());
            check_graph(case, &audit["graph"]);
            eprintln!(
                "{} {name} calls={} setup_bytes={} input_bytes={}",
                case.id, audit["calls"], audit["setup_bytes"], audit["input_bytes"]
            );
        }
    }
}

#[test]
fn empty_readers_cannot_write_or_obtain_future_answers() {
    use reader::Arm::*;
    let case = &cases()[4];
    for arm in [Log, Stock, Skill] {
        let audit = reader::trial(case, arm, true, |input| {
            assert!(!input.to_string().contains("Pier 6"));
            if input.get("question").is_some() {
                if arm == Log {
                    assert_eq!(input["log"], "");
                } else {
                    return json!({"name":"timeline","arguments":{}});
                }
            } else if input.get("hits").is_some() {
                assert_eq!(input["hits"], json!([]));
            } else {
                assert_eq!(input["error"], "not permitted");
                return json!({"action":"wait","answer":"unknown","evidence":"none"});
            }
            json!({"name":"observe","arguments":super::report()})
        });
        assert_eq!(audit["writes_attempted"], 1);
        assert!(audit["graph"].is_null());
        assert_eq!(audit["unchanged"], true);
    }
}

#[test]
fn a_reader_cannot_spend_a_ninth_call_or_turn_an_error_into_a_grade() {
    let audit = reader::trial(
        &cases()[0],
        reader::Arm::Stock,
        true,
        |_| json!({"name":"get","arguments":{}}),
    );
    assert_eq!(audit["calls"], 8);
    assert_eq!(audit["over_limit"], true);
    assert_eq!(audit["unchanged"], true);
    assert!(audit["final"].is_null());
    let mut bytes = audit["setup_bytes"].as_u64().unwrap();
    for call in audit["trace"].as_array().unwrap() {
        assert_eq!(call["delivered"], true);
        assert!(call["result"]["isError"] == true || call["result"].get("error").is_some());
        bytes += call["result"].to_string().len() as u64;
    }
    assert_eq!(audit["input_bytes"], bytes);
}
