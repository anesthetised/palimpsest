use palimpsest::{Claim, Error, Observation, Store, Write};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Observe {
    pub request_id: String,
    pub report: Observation,
    pub correction: Option<String>,
    /// ID of a conflicting observation or claim. Leaves the disagreement open.
    pub contradicts: Option<String>,
    /// ID of an earlier observation to group with this report for review.
    pub related_to: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Derive {
    pub request_id: String,
    pub key: String,
    pub claim: Claim,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revise {
    pub request_id: String,
    pub key: String,
    pub expected: Vec<String>,
    pub claim: Claim,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resolve {
    /// Copy the key from a claim hit or discover. Send free text to recall.
    pub key: String,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recall {
    /// Natural-language question or search terms.
    pub query: String,
    /// Maximum keys and observations combined, from 1 to 20. Defaults to 5.
    #[arg(long)]
    pub limit: Option<usize>,
    /// Defaults to semantic with a model and lexical otherwise.
    #[arg(long, value_name = "lexical|semantic")]
    pub mode: Option<palimpsest::RecallMode>,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Score {
    /// Natural-language question or search terms.
    pub query: String,
    /// Exact record IDs (1 to 256). Duplicates count toward the limit.
    #[arg(required = true, num_args = 1..=256)]
    pub ids: Vec<String>,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Context {
    /// Exact record IDs, in priority order (1 to 20).
    #[arg(required = true, num_args = 1..=20)]
    pub ids: Vec<String>,
    /// Maximum bytes of compact result JSON. Defaults to 8192, maximum 262144.
    #[arg(long)]
    pub max_bytes: Option<usize>,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    /// A literal phrase in the stored text. Omit to browse recent records.
    pub query: Option<String>,
    /// Only records written strictly before these Unix seconds.
    #[arg(long, value_parser = parse_cutoff)]
    pub before: Option<f64>,
    /// Exclusive record ID from the preceding page's next_after.
    #[arg(long)]
    pub after: Option<String>,
    /// Page size from 1 to 20. Defaults to 5.
    #[arg(long)]
    pub limit: Option<usize>,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Discover {
    /// Literal key prefix. Omit to explore all current keys.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Exclusive key cursor from the previous page's next_after.
    #[arg(long)]
    pub after: Option<String>,
    /// Page size from 1 to 100. Defaults to 20.
    #[arg(long)]
    pub limit: Option<usize>,
}

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Review {
    /// Flag current claims recorded before this Unix time in seconds. Omit to disable age checks.
    #[arg(long, value_parser = parse_cutoff)]
    pub before: Option<f64>,
    /// Exclusive record cursor returned in next_after.
    #[arg(long)]
    pub after: Option<String>,
    /// Records to inspect per page, from 1 to 50. Defaults to 20.
    #[arg(long)]
    pub limit: Option<usize>,
}

// A non-finite CLI value would become JSON null and silently disable age checks.
fn parse_cutoff(raw: &str) -> Result<f64, &'static str> {
    raw.parse::<f64>()
        .ok()
        .filter(|t| t.is_finite() && *t >= 0.)
        .ok_or("expected a nonnegative Unix timestamp")
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ById {
    /// A record ID returned by a tool. Use resolve for keys.
    pub id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Operation {
    Observe(Observe),
    Derive(Derive),
    Revise(Revise),
    Recall(Recall),
    Score(Score),
    Context(Context),
    Timeline(Timeline),
    Discover(Discover),
    Review(Review),
    Get(ById),
    Resolve(Resolve),
    History(ById),
    Explain(ById),
    Impact(ById),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub namespace: String,
    pub operation: Operation,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok(Value),
    Error(Value),
}

impl From<Error> for Reply {
    fn from(err: Error) -> Self {
        let code = match err {
            Error::IncompatibleStore => "incompatible_store",
            Error::Embedding(_) => "embedding_error",
            Error::RequestMismatch => "request_mismatch",
            Error::Invalid(_) => "invalid_input",
            Error::Conflict { actual } => {
                return Self::Error(json!({"code":"conflict","actual":actual}));
            }
            Error::IncompleteTraversal => "incomplete_traversal",
            _ => return Self::Error(json!({"code":"storage_error"})),
        };
        Self::Error(json!({"code":code,"message":err.to_string()}))
    }
}

impl Request {
    pub fn execute(self, store: &mut Store) -> Result<Value, Error> {
        let mut ns = store.namespace(&self.namespace)?;
        let (id, write) = match self.operation {
            Operation::Observe(Observe {
                request_id,
                report,
                correction,
                contradicts,
                related_to,
            }) => (
                request_id,
                Write::Observe {
                    report,
                    correction,
                    contradicts,
                    related_to,
                },
            ),
            Operation::Derive(Derive {
                request_id,
                key,
                claim,
            }) => (request_id, Write::Derive { key, claim }),
            Operation::Revise(Revise {
                request_id,
                key,
                expected,
                claim,
            }) => (
                request_id,
                Write::Revise {
                    key,
                    expected,
                    claim,
                },
            ),
            Operation::Context(arg) => {
                return Ok(json!(ns.context(&arg.ids, arg.max_bytes.unwrap_or(8192))?));
            }
            Operation::Recall(arg) => {
                let page = ns.recall(&arg.query, arg.limit.unwrap_or(5), arg.mode)?;
                return Ok(json!(page));
            }
            Operation::Score(arg) => return Ok(json!(ns.score(&arg.query, &arg.ids)?)),
            Operation::Timeline(arg) => {
                return Ok(json!(ns.timeline(
                    arg.query.as_deref(),
                    arg.before,
                    arg.after.as_deref(),
                    arg.limit.unwrap_or(5)
                )?));
            }
            Operation::Discover(arg) => {
                let page = ns.discover(
                    arg.prefix.as_deref().unwrap_or_default(),
                    arg.after.as_deref(),
                    arg.limit.unwrap_or(20),
                )?;
                return Ok(json!(page));
            }
            Operation::Review(arg) => {
                let page = ns.review(arg.before, arg.after.as_deref(), arg.limit.unwrap_or(20))?;
                return Ok(json!(page));
            }
            Operation::Get(arg) => return Ok(json!({"record":ns.get(&arg.id)?})),
            Operation::Resolve(arg) => return Ok(json!({"versions":ns.resolve(&arg.key)?})),
            Operation::History(arg) => return Ok(json!({"versions":ns.history(&arg.id)?})),
            Operation::Impact(arg) => return Ok(json!(ns.impact(&arg.id)?)),
            Operation::Explain(arg) => return Ok(json!({"explanation":ns.explain(&arg.id)?})),
        };
        Ok(json!({"id":ns.write_once(&id,write)?}))
    }
}
