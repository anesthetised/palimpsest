//! Offline evaluation on a fresh synthetic store. See docs/retrieval.md.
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
        self.bytes += ctx.bytes;
        self.reads += ctx.reads;
        self.returned += ctx.items.len();
        for item in &ctx.items {
            let label = &labels[&item.id];
            names.push(label.name.as_str());
            if item.needs_review {
                self.stale += 1;
            } else if let Some(origin) = &label.origin {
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
        let miss = if q.evidence.is_empty() {
            self.empty_total += 1;
            self.empty_correct += usize::from(ctx.items.is_empty());
            !ctx.items.is_empty()
        } else {
            sources.len() < q.evidence.len()
        };
        if miss {
            let missing: Vec<_> = q.evidence.difference(&sources).cloned().collect();
            self.misses.push(format!(
                "{} | {} | {}",
                q.query,
                if missing.is_empty() {
                    "expected empty".into()
                } else {
                    missing.join(", ")
                },
                names.join(", ")
            ));
        }
    }

    fn print(&mut self, strategy: Strategy, count: usize) {
        self.micros.sort_unstable();
        let percentile = |p: usize| self.micros[(self.micros.len() * p).div_ceil(100) - 1];
        println!(
            "| {strategy:?} | {}/{} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} |",
            self.found,
            self.expected,
            self.empty_correct,
            self.empty_total,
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let split = std::env::args().nth(1).unwrap_or_else(|| "dev".into());
    let path = |name| std::env::var_os(name).map(PathBuf::from).ok_or(name);
    let model = E5::load(
        &path("E5_MODEL")?,
        &path("E5_TOKENIZER")?,
        &path("E5_RUNTIME")?,
    )?;
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path(), model)?;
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
        "| Strategy | Evidence | Empty | Hits | Stale | Irrelevant | Repeats | Bytes/query | Reads | p50 µs | p95 µs |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for (i, m) in metrics.iter_mut().enumerate() {
        m.print(strategies[i], questions.len());
    }
    println!("\n| Strategy | Query | Missing | Returned |\n|---|---|---|---|");
    for (i, m) in metrics.iter().enumerate() {
        for miss in &m.misses {
            println!("| {:?} | {miss} |", strategies[i]);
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
        let mut store = Store::open(dir.path(), Hashed).unwrap();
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
            related: BTreeSet::new(),
        };
        let mut m = Metrics::default();
        m.score(&q, &labels, &ctx);
        assert_eq!((m.found, m.repeats), (1, 1));
    }
}
