//! Offline evaluation on a fresh synthetic store. See docs/retrieval.md.
mod abstain;
mod fixture;
mod rank;

use fixture::{Labels, Question};
use palimpsest::{Store, embedding::E5};
use rank::{Context, Strategy, retrieve};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

const ROUNDS: usize = 3;

#[derive(Default)]
struct Metrics {
    found: usize,
    expected: usize,
    facts: usize,
    required: usize,
    complete: usize,
    answerable: usize,
    source_only: usize,
    stale: usize,
    irrelevant: usize,
    repeats: usize,
    returned: usize,
    empty_correct: usize,
    empty_total: usize,
    bytes: usize,
    reads: usize,
    misses: Vec<String>,
    micros: Vec<u128>,
}

impl Metrics {
    fn score(&mut self, q: &Question, labels: &Labels, ctx: &Context) {
        let mut sources = BTreeSet::new();
        let mut names = Vec::new();
        let mut fresh = BTreeSet::new();
        self.bytes += ctx.bytes;
        self.reads += ctx.reads;
        self.returned += ctx.items.len();
        for item in &ctx.items {
            let label = &labels[&item.id];
            names.push(label.name.as_str());
            if item.needs_review {
                self.stale += 1;
            } else if let Some(origin) = &label.origin {
                fresh.insert(&label.name);
                if !q.evidence.contains(origin) {
                    self.irrelevant += 1;
                } else if !sources.insert(origin.clone()) {
                    self.repeats += 1;
                }
            } else if !q.related.contains(&label.name) {
                self.irrelevant += 1;
            }
        }
        self.found += sources.len();
        self.expected += q.evidence.len();
        let missing: Vec<_> = q
            .facts
            .iter()
            .filter(|(_, witnesses)| !witnesses.iter().any(|id| fresh.contains(id)))
            .map(|(detail, _)| detail.as_str())
            .collect();
        self.required += q.facts.len();
        self.facts += q.facts.len() - missing.len();
        let miss = if q.evidence.is_empty() {
            self.empty_total += 1;
            self.empty_correct += usize::from(ctx.items.is_empty());
            !ctx.items.is_empty()
        } else {
            self.answerable += 1;
            self.complete += usize::from(missing.is_empty());
            self.source_only += usize::from(sources == q.evidence && !missing.is_empty());
            !missing.is_empty() || sources != q.evidence
        };
        if miss {
            let origins: Vec<_> = q.evidence.difference(&sources).cloned().collect();
            self.misses.push(format!(
                "{} | {} | {} | {}",
                q.query,
                origins.join(", "),
                if q.evidence.is_empty() {
                    "expected empty".into()
                } else {
                    missing.join(", ")
                },
                names.join(", ")
            ));
        }
    }

    fn coverage(&self) -> String {
        format!(
            "{}/{} | {}/{} | {}/{} | {} | {}/{}",
            self.found,
            self.expected,
            self.facts,
            self.required,
            self.complete,
            self.answerable,
            self.source_only,
            self.empty_correct,
            self.empty_total
        )
    }

    fn print(&mut self, strategy: Strategy, count: usize) {
        self.micros.sort_unstable();
        let percentile = |p: usize| self.micros[(self.micros.len() * p).div_ceil(100) - 1];
        println!(
            "| {strategy:?} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            self.coverage(),
            self.returned,
            self.stale,
            self.irrelevant,
            self.repeats,
            self.bytes / count,
            self.reads,
            percentile(50),
            percentile(95)
        );
    }
}

fn temporary_store(
    dir: &tempfile::TempDir,
    encoder: impl palimpsest::embedding::Embedder + 'static,
) -> Result<Store, Box<dyn std::error::Error>> {
    let path = dir.path().join("store");
    palimpsest::platform::private_dir(&path)?;
    Ok(Store::open(&path, encoder)?)
}

fn load_e5() -> Result<E5, Box<dyn std::error::Error>> {
    let path = |name| std::env::var_os(name).map(PathBuf::from).ok_or(name);
    Ok(E5::load(
        &path("E5_MODEL")?,
        &path("E5_TOKENIZER")?,
        &path("E5_RUNTIME")?,
    )?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let split = std::env::args().nth(1).unwrap_or_else(|| "dev".into());
    if split == "budget" {
        return budget();
    }
    if split == "abstain" {
        return abstain::run();
    }
    if !matches!(split.as_str(), "dev" | "held-out") {
        return Err("select dev, held-out, budget or abstain".into());
    }
    let model = load_e5()?;
    let dir = tempfile::tempdir()?;
    let mut store = crate::temporary_store(&dir, model)?;
    let space = store.vector_space();
    let mut ns = store.namespace("synthetic")?;
    let labels = fixture::seed(&mut ns)?;
    let questions = fixture::questions(&split, &labels)?;
    let strategies = [
        Strategy::Lexical,
        Strategy::Vector,
        Strategy::Hybrid,
        Strategy::Filtered,
        Strategy::LexicalGraph,
        Strategy::Graph,
    ];
    let mut metrics = strategies.map(|_| Metrics::default());
    for strategy in strategies {
        retrieve(&mut ns, "warmup", strategy)?;
    }
    for round in 0..ROUNDS {
        for (index, q) in questions.iter().enumerate() {
            // Rotate the order so one strategy does not always pay the first read.
            for offset in 0..strategies.len() {
                let i = (round + index + offset) % strategies.len();
                let start = Instant::now();
                let ctx = retrieve(&mut ns, &q.query, strategies[i])?;
                metrics[i].micros.push(start.elapsed().as_micros());
                if round == 0 {
                    metrics[i].score(q, &labels, &ctx);
                }
            }
        }
    }
    println!("## v1 {split}\n");
    println!(
        "{} records, {} queries, k = {}, {} bytes, {} rounds.\n",
        labels.len(),
        questions.len(),
        rank::K,
        rank::BYTES,
        ROUNDS
    );
    println!(
        "Encoder `{}` at `{}`, `{}`, {} dimensions.\n",
        space.provider, space.revision, space.preprocessing, space.dimensions
    );
    println!(
        "| Strategy | Evidence | Facts | Complete | Source-only | Empty | Hits | Stale | Irrelevant | Repeats | Bytes/query | Reads | p50 µs | p95 µs |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (i, m) in metrics.iter_mut().enumerate() {
        m.print(strategies[i], questions.len());
    }
    print_misses(&strategies, &metrics);
    Ok(())
}

fn print_misses(strategies: &[Strategy], metrics: &[Metrics]) {
    println!(
        "\n| Strategy | Query | Missing origins | Missing facts | Returned |\n|---|---|---|---|---|"
    );
    for (i, m) in metrics.iter().enumerate() {
        for miss in &m.misses {
            println!("| {:?} | {miss} |", strategies[i]);
        }
    }
}

const PACKERS: [Strategy; 4] = [
    Strategy::LexicalGraph,
    Strategy::ByOrigin,
    Strategy::ExactCopy,
    Strategy::WithDisputes,
];
const BUDGETS: [usize; 3] = [256, rank::BYTES, 512];

fn budget() -> Result<(), Box<dyn std::error::Error>> {
    for split in ["dev", "held-out", "cases"] {
        let dir = tempfile::tempdir()?;
        let mut store = crate::temporary_store(&dir, palimpsest::embedding::Hashed)?;
        let mut space = store.namespace("synthetic")?;
        let labels = if split == "cases" {
            fixture::seed_cases(&mut space)?
        } else {
            fixture::seed(&mut space)?
        };
        let questions = fixture::questions(split, &labels)?;
        for bytes in BUDGETS {
            let mut metrics = PACKERS.map(|_| Metrics::default());
            println!("\n## {split}, {bytes} bytes, up to {} items\n", rank::K);
            println!(
                "| Strategy | Evidence | Facts | Complete | Source-only | Empty | Stale | Irrelevant | Repeats | Reads |"
            );
            println!("|---|---|---|---|---|---|---|---|---|---|");
            for (strategy, m) in PACKERS.iter().zip(&mut metrics) {
                for q in &questions {
                    let ctx = rank::pack(&mut space, &q.query, *strategy, bytes)?;
                    m.score(q, &labels, &ctx);
                }
                println!(
                    "| {strategy:?} | {} | {} | {} | {} | {} |",
                    m.coverage(),
                    m.stale,
                    m.irrelevant,
                    m.repeats,
                    m.reads
                );
            }
            print_misses(&PACKERS, &metrics);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use palimpsest::embedding::Hashed;

    #[test]
    fn splits_use_distinct_evidence_and_scoring_credits_each_source_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = crate::temporary_store(&dir, Hashed).unwrap();
        let mut ns = store.namespace("synthetic").unwrap();
        let labels = fixture::seed(&mut ns).unwrap();
        let origins = |split| {
            fixture::questions(split, &labels)
                .unwrap()
                .into_iter()
                .flat_map(|q| q.evidence)
                .collect::<BTreeSet<_>>()
        };
        assert!(origins("dev").is_disjoint(&origins("held-out")));

        let ctx = retrieve(&mut ns, "planetarium wristband", Strategy::Lexical).unwrap();
        assert!(ctx.bytes <= rank::BYTES && ctx.items.len() <= rank::K);
        let q = Question {
            query: String::new(),
            evidence: BTreeSet::from(["pass".into()]),
            facts: [(
                "copper".into(),
                BTreeSet::from(["pass".into(), "pass-copy".into()]),
            )]
            .into(),
            related: BTreeSet::new(),
        };
        let mut m = Metrics::default();
        m.score(&q, &labels, &ctx);
        assert_eq!((m.found, m.repeats, m.facts, m.complete), (1, 1, 1, 1));
    }

    #[test]
    fn only_current_evidence_can_cover_facts_and_empty_has_its_own_denominator() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = crate::temporary_store(&dir, Hashed).unwrap();
        let mut ns = store.namespace("synthetic").unwrap();
        let labels = fixture::seed(&mut ns).unwrap();
        let questions = fixture::questions("dev", &labels).unwrap();
        let fern = questions
            .iter()
            .find(|q| q.evidence.contains("fern"))
            .unwrap();
        let mut ctx = retrieve(&mut ns, "fern", Strategy::LexicalGraph).unwrap();
        let mut m = Metrics::default();
        m.score(fern, &labels, &ctx);
        assert_eq!((m.found, m.facts, m.complete), (1, 2, 1));
        ctx.items[0].needs_review = true;
        m.score(fern, &labels, &ctx);
        assert_eq!((m.found, m.facts, m.complete, m.stale), (1, 2, 1, 1));
        let no_answer = questions.iter().find(|q| q.evidence.is_empty()).unwrap();
        m.score(no_answer, &labels, &Context::default());
        assert_eq!((m.answerable, m.complete, m.empty_correct), (2, 1, 1));
    }

    #[test]
    fn swapping_a_second_detail_can_hide_a_miss_behind_full_origin_coverage() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = crate::temporary_store(&dir, Hashed).unwrap();
        let mut ns = store.namespace("cases").unwrap();
        let labels = fixture::seed_cases(&mut ns).unwrap();
        let questions = fixture::questions("cases", &labels).unwrap();
        let evaluate = |ns: &mut palimpsest::Namespace<'_>, strategy, detail: &str| {
            let q = questions
                .iter()
                .find(|q| q.facts.contains_key(detail))
                .unwrap();
            let ctx = retrieve(ns, &q.query, strategy).unwrap();
            let mut m = Metrics::default();
            m.score(q, &labels, &ctx);
            m
        };
        let swapped = evaluate(&mut ns, Strategy::ByOrigin, "21:30");
        assert_eq!(
            (swapped.found, swapped.expected, swapped.source_only),
            (2, 2, 1)
        );
        assert_eq!(
            (swapped.facts, swapped.required, swapped.complete),
            (2, 3, 0)
        );
        assert!(swapped.misses[0].contains("left wrist"));
        let safe = evaluate(&mut ns, Strategy::ExactCopy, "21:30");
        assert!(safe.misses[0].contains("21:30"));
        assert!(!safe.misses[0].contains("left wrist"));
        assert_eq!(
            evaluate(&mut ns, Strategy::ExactCopy, "five coins").complete,
            1
        );
        assert_eq!(
            evaluate(&mut ns, Strategy::WithDisputes, "east report").facts,
            2
        );
        for strategy in PACKERS {
            assert_eq!(evaluate(&mut ns, strategy, "Pier 12").complete, 1);
            assert_eq!(evaluate(&mut ns, strategy, "poster at 19:00").found, 2);
        }
    }

    #[test]
    fn every_packer_charges_complete_json_lines_including_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = crate::temporary_store(&dir, Hashed).unwrap();
        let mut ns = store.namespace("cases").unwrap();
        let labels = fixture::seed_cases(&mut ns).unwrap();
        for q in fixture::questions("cases", &labels).unwrap() {
            for strategy in PACKERS {
                for limit in BUDGETS {
                    let ctx = rank::pack(&mut ns, &q.query, strategy, limit).unwrap();
                    let mut bytes = Vec::new();
                    for item in &ctx.items {
                        serde_json::to_writer(&mut bytes, item).unwrap();
                        bytes.push(b'\n');
                    }
                    assert_eq!(ctx.bytes, bytes.len());
                    assert!(ctx.items.len() <= rank::K && bytes.len() <= limit);
                }
            }
        }
    }
}
