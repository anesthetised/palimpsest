//! All policies see the same packed context. Only the evaluator sees the labels.
use crate::{fixture, load_e5, rank};
use palimpsest::{Store, embedding::Embedder};
use serde::Deserialize;
use std::{collections::BTreeSet, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    known: String,
    unknown: String,
    // Each required fact has one current observation as its witness.
    required: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Questions {
    pairs: Vec<Pair>,
    controls: Vec<String>,
}

const DEV: (&str, &str) = (
    include_str!("abstain/dev-records.json"),
    include_str!("abstain/dev.json"),
);
const HELD_OUT: (&str, &str) = (
    include_str!("abstain/held-out-records.json"),
    include_str!("abstain/held-out.json"),
);

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn coverage(query: &str, ctx: &rank::Context) -> (f32, f32) {
    let terms = words(query);
    let fraction = |n: usize| n as f32 / terms.len().max(1) as f32;
    let mut best = 0;
    let mut union = BTreeSet::new();
    for item in &ctx.items {
        let tokens = words(&item.text);
        best = best.max(terms.intersection(&tokens).count());
        union.extend(tokens);
    }
    (fraction(best), fraction(terms.intersection(&union).count()))
}

#[derive(Clone, Copy, Debug)]
struct Scores {
    single: f32,
    union: f32,
    cosine: f32,
}

fn score(store: &mut Store, query: &str, ctx: &rank::Context) -> Result<(Scores, u128)> {
    let (single, union) = coverage(query, ctx);
    let start = Instant::now();
    let vector = store.embed_query(query)?;
    let mut cosine = f32::NEG_INFINITY;
    for item in &ctx.items {
        let passage = store.passage("synthetic", &item.id)?;
        cosine = cosine.max(vector.similarity(&passage)?);
    }
    Ok((
        Scores {
            single,
            union,
            cosine,
        },
        start.elapsed().as_micros(),
    ))
}

struct Sample {
    query: String,
    packed: Vec<String>,
    scores: Option<Scores>,
}

struct Trial {
    known: Sample,
    unknown: Sample,
    complete: bool,
}

struct Run {
    trials: Vec<Trial>,
    controls: Vec<Sample>,
    times: Vec<u128>,
}

fn measure((records, queries): (&str, &str), model: impl Embedder + 'static) -> Result<Run> {
    let dir = tempfile::tempdir()?;
    let mut store = crate::temporary_store(&dir, model)?;
    let labels = fixture::seed_records(&mut store.namespace("synthetic")?, records)?;
    let questions: Questions = serde_json::from_str(queries)?;
    let mut times = Vec::new();
    let mut sample = |query: String| -> Result<Sample> {
        let ctx = rank::retrieve(
            &mut store.namespace("synthetic")?,
            &query,
            rank::Strategy::LexicalGraph,
        )?;
        let scores = if ctx.items.is_empty() {
            None
        } else {
            let (scores, micros) = score(&mut store, &query, &ctx)?;
            times.push(micros);
            Some(scores)
        };
        let packed = ctx
            .items
            .into_iter()
            .map(|item| {
                assert!(!item.needs_review);
                labels[&item.id].name.clone()
            })
            .collect();
        Ok(Sample {
            query,
            packed,
            scores,
        })
    };
    let mut trials = Vec::new();
    for pair in questions.pairs {
        assert!(!pair.required.is_empty());
        for id in &pair.required {
            assert!(
                labels.values().any(|l| l.name == *id && l.origin.is_some()),
                "unknown witness {id}"
            );
        }
        let known = sample(pair.known)?;
        let unknown = sample(pair.unknown)?;
        let complete = pair.required.iter().all(|id| known.packed.contains(id));
        trials.push(Trial {
            known,
            unknown,
            complete,
        });
    }
    let controls = questions
        .controls
        .into_iter()
        .map(sample)
        .collect::<Result<_>>()?;
    times.sort_unstable();
    Ok(Run {
        trials,
        controls,
        times,
    })
}

// The highest inclusive thresholds retaining every complete development context.
fn calibrate(dev: &Run) -> Result<Scores> {
    dev.trials
        .iter()
        .filter(|t| t.complete)
        .filter_map(|t| t.known.scores)
        .reduce(|a, b| Scores {
            single: a.single.min(b.single),
            union: a.union.min(b.union),
            cosine: a.cosine.min(b.cosine),
        })
        .ok_or_else(|| "no complete development contexts".into())
}

#[derive(Clone, Copy, Debug)]
enum Policy {
    Baseline,
    Single(f32),
    Union(f32),
    Cosine(f32),
}

impl Policy {
    fn keep(self, sample: &Sample) -> bool {
        sample.scores.is_some_and(|s| match self {
            Self::Baseline => true,
            Self::Single(t) => s.single >= t,
            Self::Union(t) => s.union >= t,
            Self::Cosine(t) => s.cosine >= t,
        })
    }
}

#[derive(Default, Debug, PartialEq)]
struct Counts {
    complete: usize,
    incomplete: usize,
    unsupported: usize,
    controls: usize,
    pairs: usize,
}

fn count(run: &Run, policy: Policy) -> Counts {
    let mut counts = Counts::default();
    for t in &run.trials {
        let accepted = policy.keep(&t.known);
        let false_hit = policy.keep(&t.unknown);
        counts.complete += usize::from(t.complete && accepted);
        counts.incomplete += usize::from(!t.complete && accepted);
        counts.unsupported += usize::from(false_hit);
        counts.pairs += usize::from(t.complete && accepted && !false_hit);
    }
    counts.controls = run.controls.iter().filter(|s| policy.keep(s)).count();
    counts
}

// A threshold cannot keep the known side alone if its score is tied or lower.
fn pair_order(run: &Run, field: fn(Scores) -> f32) -> (usize, usize) {
    let mut higher = 0;
    let mut compared = 0;
    for trial in run.trials.iter().filter(|t| t.complete) {
        if let (Some(known), Some(unknown)) = (trial.known.scores, trial.unknown.scores) {
            higher += usize::from(field(known) > field(unknown));
            compared += 1;
        }
    }
    (higher, compared)
}

fn report(name: &str, run: &Run, cut: Scores) {
    let n = run.trials.len();
    let full = run.trials.iter().filter(|t| t.complete).count();
    let empty = run
        .trials
        .iter()
        .filter(|t| t.known.scores.is_none())
        .count();
    println!("## {name}\n\nPairs: {n}. Empty contexts for answerable questions: {empty}.");
    if !run.times.is_empty() {
        let p50 = run.times[(run.times.len() - 1) / 2];
        println!(
            "E5 scoring p50 {p50} µs over {} nonempty contexts.",
            run.times.len()
        );
    }
    println!(
        "\n| Policy | Complete kept | Incomplete kept | Unsupported kept | Controls kept | Pairs solved |\n|---|---|---|---|---|---|"
    );
    for policy in [
        Policy::Baseline,
        Policy::Single(cut.single),
        Policy::Union(cut.union),
        Policy::Cosine(cut.cosine),
        Policy::Single(2. / 3.),
        Policy::Union(2. / 3.),
    ] {
        let c = count(run, policy);
        println!(
            "| {policy:?} | {}/{full} | {}/{} | {}/{n} | {}/{} | {}/{n} |",
            c.complete,
            c.incomplete,
            n - full - empty,
            c.unsupported,
            c.controls,
            run.controls.len(),
            c.pairs
        );
    }
    let (single, compared) = pair_order(run, |s| s.single);
    let (union, _) = pair_order(run, |s| s.union);
    let (cosine, _) = pair_order(run, |s| s.cosine);
    println!(
        "\nComplete side scored higher: Single {single}/{compared}, Union {union}/{compared}, Cosine {cosine}/{compared}."
    );
    println!("\n| Label | Query | Packed | Single | Union | Cosine |\n|---|---|---|---|---|---|");
    let row = |label: &str, sample: &Sample| {
        let values = match sample.scores {
            None => "- | - | -".into(),
            Some(s) => format!("{} | {} | {}", s.single, s.union, s.cosine),
        };
        println!(
            "| {label} | {} | {} | {values} |",
            sample.query,
            sample.packed.join(", ")
        );
    };
    for t in &run.trials {
        row(if t.complete { "complete" } else { "missing" }, &t.known);
        row("unsupported", &t.unknown);
    }
    for control in &run.controls {
        row("control", control);
    }
    println!();
}

pub fn run() -> Result<()> {
    let dev = measure(DEV, load_e5()?)?;
    let cut = calibrate(&dev)?;
    report("Development", &dev, cut);
    report("Held-out", &measure(HELD_OUT, load_e5()?)?, cut);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use palimpsest::embedding::Hashed;

    #[test]
    fn matching_all_terms_across_records_can_mix_two_venues() {
        let mut ctx = rank::Context::default();
        for text in ["Museum ticket price", "Theatre parking price"] {
            ctx.items.push(rank::Item {
                id: text.into(),
                text: text.into(),
                needs_review: false,
            });
        }
        assert_eq!(coverage("MUSEUM parking price?", &ctx), (2. / 3., 1.));
    }

    fn sample(score: Option<f32>) -> Sample {
        Sample {
            query: String::new(),
            packed: vec![],
            scores: score.map(|s| Scores {
                single: s,
                union: s,
                cosine: s,
            }),
        }
    }

    #[test]
    fn calibration_and_credit_require_complete_evidence() {
        let trial = |known, unknown, complete| Trial {
            known: sample(known),
            unknown: sample(unknown),
            complete,
        };
        let mut run = Run {
            trials: vec![trial(None, Some(0.1), false), trial(Some(0.2), None, false)],
            controls: vec![sample(None), sample(Some(0.9))],
            times: vec![],
        };
        assert!(calibrate(&run).is_err());
        run.trials.push(trial(Some(0.8), Some(0.1), true));
        run.trials.push(trial(Some(1.), Some(0.8), true));
        let cut = calibrate(&run).unwrap();
        assert_eq!(cut.cosine, 0.8);
        assert_eq!(pair_order(&run, |s| s.cosine), (2, 2));
        assert_eq!(
            count(&run, Policy::Cosine(cut.cosine)),
            Counts {
                complete: 2,
                incomplete: 0,
                unsupported: 1,
                controls: 1,
                pairs: 1,
            }
        );
        assert_eq!(count(&run, Policy::Baseline).incomplete, 1);
        assert!(!Policy::Single(0.).keep(&sample(None)));
        run.trials.push(trial(Some(0.6), Some(0.6), true));
        assert_eq!(pair_order(&run, |s| s.single), (2, 3));
    }

    #[test]
    fn both_splits_exercise_corrections_and_retrieval_misses_without_model_files() {
        let mut queries = BTreeSet::new();
        for (data, correction) in [(DEV, "lab"), (HELD_OUT, "race")] {
            let run = measure(data, Hashed).unwrap();
            assert_eq!((run.trials.len(), run.controls.len()), (17, 4));
            assert!(
                run.trials
                    .iter()
                    .any(|t| t.complete && t.known.packed.iter().any(|id| id == correction))
            );
            assert!(run.trials.iter().any(|t| t.known.scores.is_none()));
            assert!(
                run.trials
                    .iter()
                    .any(|t| !t.complete && t.known.scores.is_some())
            );
            for trial in run.trials {
                assert!(queries.insert(trial.known.query));
                assert!(queries.insert(trial.unknown.query));
            }
            for control in run.controls {
                assert!(queries.insert(control.query));
            }
        }
    }
}
