#![cfg(feature = "e5")]

use palimpsest::embedding::E5;
use palimpsest::{Observation, RecallHit, RecallMode, Store};
use std::path::PathBuf;

#[test]
fn rejects_missing_and_invalid_artifacts_before_loading_native_code() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let invalid = dir.path().join("invalid");
    std::fs::write(&invalid, b"wrong artifact").unwrap();
    assert!(E5::load(&missing, &missing, &missing).is_err());
    assert!(E5::load(&invalid, &invalid, &invalid).is_err());
}

#[test]
#[ignore = "requires verified local E5 files and a trusted ONNX Runtime library"]
fn multilingual_paraphrases_rank_above_unrelated_passages() {
    let path = |name| PathBuf::from(std::env::var_os(name).expect("missing local path"));
    let model = path("E5_MODEL");
    let tokenizer = path("E5_TOKENIZER");
    let runtime = path("E5_RUNTIME");
    let dir = tempfile::tempdir().unwrap();
    assert!(E5::load(&dir.path().join("missing"), &tokenizer, &runtime).is_err());
    assert!(E5::load(&tokenizer, &tokenizer, &runtime).is_err());
    let encoder = E5::load(&model, &tokenizer, &runtime).unwrap();
    let mut store = Store::open(dir.path(), encoder).unwrap();
    let mut add = |text: &str| {
        let report = Observation {
            text: text.into(),
            origin: "fixture".into(),
            reported_by: "author".into(),
            occurred_at: None,
        };
        store
            .namespace("demo")
            .unwrap()
            .observe(report, None)
            .unwrap()
    };
    let train = add("The last train to Paris departs at midnight.");
    let food = add("For pizza dough, mix flour, yeast, water and salt.");
    let train_vector = store.passage("demo", &train).unwrap();
    let food_vector = store.passage("demo", &food).unwrap();
    for (query, id, expected, other) in [
        (
            "À quelle heure part le dernier train pour Paris ?",
            &train,
            &train_vector,
            &food_vector,
        ),
        (
            "¿Qué ingredientes necesito para hacer masa de pizza?",
            &food,
            &food_vector,
            &train_vector,
        ),
        (
            "パリ行きの最終列車は何時ですか？",
            &train,
            &train_vector,
            &food_vector,
        ),
    ] {
        let q = store.embed_query(query).unwrap();
        let positive = q.similarity(expected).unwrap();
        let negative = q.similarity(other).unwrap();
        eprintln!("relevant {positive:.3}, unrelated {negative:.3}");
        assert!(positive > negative);
        let selected = store
            .namespace("demo")
            .unwrap()
            .score(query, std::slice::from_ref(id))
            .unwrap();
        assert!(selected.complete);
        assert!((selected.scores[0].similarity - positive).abs() < 1e-6);
        let page = store
            .namespace("demo")
            .unwrap()
            .recall(query, 1, None)
            .unwrap();
        assert_eq!(page.mode, RecallMode::Semantic);
        assert!(
            matches!(page.hits.as_slice(), [RecallHit::Observation {id: found, ..}] if found == id),
            "{page:?}"
        );
    }
    assert!(store.embed_query(&"example ".repeat(600)).is_ok());
}
