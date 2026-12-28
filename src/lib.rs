//! Versioned observations and claims for a single local store owner.
pub mod embedding;
#[doc(hidden)]
pub mod platform;
mod store;
pub use store::{
    CandidateReason, Dependent, EvidenceContext, EvidenceItem, Impact, Namespace, ReviewCandidate,
    ReviewPage, Store, VisibilityChange,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Tentative,
    Supported,
    WellSupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    DirectStatement,
    DirectObservation,
    Inference,
    IndependentCorroboration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Assessment {
    Unassessed,
    Assessed {
        confidence: Confidence,
        basis: Vec<Basis>,
        rationale: String,
    },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub text: String,
    pub origin: String,
    pub reported_by: String,
    /// Unix seconds, if known. The store separately timestamps the write.
    pub occurred_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub text: String,
    pub author: String,
    pub premises: Vec<String>,
    pub assessment: Assessment,
}

/// A logical mutation. Embeddings are derived inputs and do not identify the request.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Write {
    Observe {
        report: Observation,
        correction: Option<String>,
        // Preserve the serialized input of writes made before these links existed.
        #[serde(skip_serializing_if = "Option::is_none")]
        contradicts: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        related_to: Option<String>,
    },
    Derive {
        key: String,
        claim: Claim,
    },
    Revise {
        key: String,
        expected: Vec<String>,
        claim: Claim,
    },
}

/// A single stored version and its direct links. Times are Unix seconds.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Record {
    Observation {
        id: String,
        recorded_at: f64,
        report: Observation,
        corrects: Vec<String>,
        corrected_by: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        contradicts: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        related_to: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        related_from: Vec<String>,
    },
    Claim {
        id: String,
        recorded_at: f64,
        key: String,
        claim: Claim,
        current: bool,
        supersedes: Vec<String>,
        superseded_by: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        contradicts: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecallMode {
    Lexical,
    Semantic,
}

impl std::str::FromStr for RecallMode {
    type Err = Error;

    fn from_str(mode: &str) -> Result<Self, Error> {
        match mode {
            "lexical" => Ok(Self::Lexical),
            "semantic" => Ok(Self::Semantic),
            _ => Err(Error::Invalid("expected lexical or semantic")),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RecallPage {
    pub namespace: String,
    pub mode: RecallMode,
    pub hits: Vec<RecallHit>,
}

#[derive(Debug, Serialize)]
pub struct ScoreResult {
    pub namespace: String,
    /// The store's vector generation. An offline reindex increments it.
    pub generation: u64,
    pub scores: Vec<RecordScore>,
    pub unavailable_ids: Vec<String>,
    /// True when every distinct requested ID has a score.
    pub complete: bool,
}

#[derive(Debug, Serialize)]
pub struct RecordScore {
    pub id: String,
    pub similarity: f32,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecallReason {
    Recent,
    PhraseMatch,
    TermMatch,
    VectorMatch { similarity: f64 },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecallHit {
    Observation {
        id: String,
        origin: Option<String>,
        reported_by: Option<String>,
        excerpt: String,
        reason: RecallReason,
        needs_review: bool,
        corrects: Vec<String>,
        corrected_by: Vec<String>,
        contradicts: Vec<String>,
        context: RecallContext,
        occurred_at: Option<i64>,
    },
    Claim {
        key: String,
        matched_id: String,
        reason: RecallReason,
        versions: Vec<RecallVersion>,
    },
}

#[derive(Debug, Serialize)]
pub struct TimelinePage {
    pub namespace: String,
    pub hits: Vec<TimelineEntry>,
    pub next_after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TimelineEntry {
    pub recorded_at: f64,
    #[serde(flatten)]
    pub hit: RecallHit,
}

/// A bounded preview of explicit disagreements and corrections, outside the hit limit.
#[derive(Debug, Serialize)]
pub struct RecallContext {
    pub items: Vec<ContextItem>,
    pub complete: bool,
}

#[derive(Debug, Serialize)]
pub struct ContextItem {
    pub change: Change,
    pub from_id: String,
    pub id: String,
    pub excerpt: String,
    /// Only set when a report disputes a claim version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct RecallVersion {
    pub context: RecallContext,
    pub id: String,
    pub excerpt: String,
    pub needs_review: bool,
}

#[derive(Debug, Serialize)]
pub struct KeySummary {
    pub key: String,
    /// An excerpt only when there is a single current interpretation.
    pub description: Option<String>,
    pub head_count: usize,
    pub needs_review: bool,
}

#[derive(Debug, Serialize)]
pub struct KeyPage {
    pub namespace: String,
    pub keys: Vec<KeySummary>,
    pub next_after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Explanation {
    pub id: String,
    pub claim: Claim,
    pub origins: Vec<String>,
    pub needs_review: bool,
    pub reasons: Vec<ReviewReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Correction,
    Revision,
    Contradiction,
}

#[derive(Debug, Serialize)]
pub struct ReviewReason {
    pub change: Change,
    /// From the requested version through zero or more premises to the reason for review.
    pub path: Vec<String>,
}

#[derive(Debug)]
pub enum Error {
    Busy,
    IncompatibleStore,
    Embedding(&'static str),
    RequestMismatch,
    Conflict { actual: Vec<String> },
    Invalid(&'static str),
    IncompleteTraversal,
    Io(std::io::Error),
    Database(Box<yantrikdb::YantrikDbError>),
    Metadata(serde_json::Error),
}

impl From<yantrikdb::YantrikDbError> for Error {
    fn from(e: yantrikdb::YantrikDbError) -> Self {
        Self::Database(Box::new(e))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RequestMismatch => f.write_str("request ID already used and unavailable for this write"),
            Self::IncompatibleStore => f.write_str(
                "incompatible store. Keep the original intact. Open a copy with the version that \
                 created it. Use a compatible release to export a snapshot and restore into a new directory",
            ),
            Self::Busy => f.write_str("store already has an owner"),
            Self::Conflict { .. } => f.write_str("the current versions have changed"),
            Self::Invalid(msg) | Self::Embedding(msg) => f.write_str(msg),
            Self::IncompleteTraversal => f.write_str("graph traversal exceeded its limit"),
            Self::Io(e) => e.fmt(f),
            Self::Database(_) => f.write_str("database operation failed"),
            Self::Metadata(_) => f.write_str("invalid record metadata"),
        }
    }
}
impl std::error::Error for Error {}
