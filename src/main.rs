mod command;
mod ipc;
mod mcp;

use clap::{CommandFactory, Parser, Subcommand, error::ErrorKind};
use command::{ById, Operation, Reply, Resolve};
use palimpsest::{Store, embedding::Hashed};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Local, versioned memory for agents")]
struct Args {
    /// Private store directory (required except for skill).
    #[arg(long)]
    store: Option<PathBuf>,
    /// Namespace for memory operations (defaults to "default").
    #[arg(long)]
    namespace: Option<String>,
    /// Idle lifetime of the owner if started here (auto-start defaults to 300 seconds).
    #[arg(long, global=true, value_parser=clap::value_parser!(u64).range(1..=86400))]
    idle_seconds: Option<u64>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(flatten)]
    Store(Action),
    /// Print the bundled SKILL.md to stdout without accessing a store.
    Skill,
}

const STORE_HINT: &str = "Pass --store <STORE> before the command.";

#[derive(clap::Args)]
struct Visibility {
    /// Exact record ID in this namespace.
    id: String,
    /// Apply the change with the token from a matching preview.
    #[arg(long, value_name = "TOKEN")]
    confirm: Option<String>,
}

#[derive(Subcommand)]
#[command(mut_subcommands = |cmd| cmd.after_help(STORE_HINT))]
enum Action {
    /// Create a private store directory and initialize the database.
    Init,
    /// Preview or confirm reversible hiding in a stopped store.
    Forget(Visibility),
    /// Preview or confirm recovery of a hidden record in a stopped store.
    Recover(Visibility),
    /// Export all namespaces from a stopped store to a new archive.
    Export { archive: PathBuf },
    /// Restore all namespaces from an archive into a new store directory.
    Restore {
        archive: PathBuf,
        /// Rebuild passage vectors with a pinned local E5 model.
        #[cfg(feature = "e5")]
        #[arg(long, num_args=3, value_names=["MODEL", "TOKENIZER", "RUNTIME"])]
        e5: Option<Vec<PathBuf>>,
    },
    /// Run the exclusive store owner in the foreground.
    Serve {
        /// Opt into the local multilingual E5 encoder for this owner.
        #[cfg(feature = "e5")]
        #[arg(long, num_args=3, value_names=["MODEL", "TOKENIZER", "RUNTIME"])]
        e5: Option<Vec<PathBuf>>,
        /// Reuse matching observation vectors from a stopped store when building a new one.
        #[cfg(feature = "e5")]
        #[arg(long, requires = "e5", value_name = "DIRECTORY")]
        reuse_passages_from: Option<PathBuf>,
    },
    /// Rebuild the passage index across all namespaces with the owner stopped.
    #[cfg(feature = "e5")]
    Reindex {
        /// Return to the model-free encoder.
        #[arg(long, conflicts_with = "e5", required_unless_present = "e5")]
        hashed: bool,
        /// Use a pinned local E5 model.
        #[arg(long, num_args=3, value_names=["MODEL", "TOKENIZER", "RUNTIME"])]
        e5: Option<Vec<PathBuf>>,
    },
    /// Expose memory operations via MCP on stdio.
    Mcp,
    /// Record a report from stdin JSON.
    Observe,
    /// Create a named claim from stdin JSON.
    Derive,
    /// Replace expected versions from stdin JSON.
    Revise,
    /// Find observations and current claims by natural-language query.
    Recall(command::Recall),
    /// Compare a query to selected record IDs using a semantic encoder.
    Score(command::Score),
    /// Collect attributed evidence, corrections, disagreements and versions for selected IDs.
    Context(command::Context),
    /// Browse recent observations and current claims, optionally matching a phrase.
    Timeline(command::Timeline),
    /// List current keys with review flags and short descriptions.
    Discover(command::Discover),
    /// List evidence worth reviewing without changing any record.
    Review(command::Review),
    /// Read one observation or claim version by ID.
    Get { id: String },
    /// Resolve current claim versions by key.
    Resolve { key: String },
    /// List predecessor IDs of a claim version.
    History { id: String },
    /// Explain the premises of a claim version.
    Explain { id: String },
    /// Trace current claims that depend on this exact record. Check complete before ruling out dependencies.
    Impact { id: String },
}

#[cfg(feature = "e5")]
fn load_e5(paths: &[PathBuf]) -> Result<palimpsest::embedding::E5, palimpsest::Error> {
    let [model, tokenizer, runtime] = paths else {
        return Err(palimpsest::Error::Invalid(
            "expected model, tokenizer and runtime paths",
        ));
    };
    palimpsest::embedding::E5::load(model, tokenizer, runtime)
}

fn input<T: serde::de::DeserializeOwned>() -> Result<T, &'static str> {
    let mut buf = Vec::new();
    std::io::stdin()
        .take(1_048_577)
        .read_to_end(&mut buf)
        .map_err(|_| "stdin read failed")?;
    if buf.len() > 1_048_576 {
        return Err("request too large");
    }
    serde_json::from_slice(&buf).map_err(|_| "invalid JSON input for this operation")
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("palimpsest: {e}");
            if matches!(
                e.downcast_ref::<palimpsest::Error>(),
                Some(palimpsest::Error::IncompatibleStore)
            ) {
                ExitCode::from(ipc::INCOMPATIBLE_STORE)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

async fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let action = match args.command {
        Command::Skill => {
            std::io::stdout().write_all(include_bytes!("../skills/palimpsest/SKILL.md"))?;
            return Ok(());
        }
        Command::Store(action) => action,
    };
    let Some(dir) = args.store else {
        Args::command()
            .error(ErrorKind::MissingRequiredArgument, STORE_HINT)
            .exit();
    };
    // A missing source must stay absent even if both arguments name it.
    #[cfg(feature = "e5")]
    if let Action::Serve {
        reuse_passages_from: Some(source),
        ..
    } = &action
    {
        #[cfg(windows)]
        palimpsest::platform::local_path(source)?;
        source.symlink_metadata()?;
    }
    if matches!(action, Action::Export { .. } | Action::Restore { .. }) {
        if args.namespace.is_some() {
            return Err("export and restore apply to all namespaces".into());
        }
    } else if !matches!(action, Action::Forget(_) | Action::Recover(_)) {
        ipc::private_dir(&dir)?;
    }
    let client = ipc::Client {
        dir,
        namespace: args.namespace.unwrap_or_else(|| "default".into()),
        idle_seconds: args.idle_seconds.unwrap_or(300),
    };
    let op = match action {
        Action::Init => {
            Store::open(&client.dir, Hashed)?;
            return Ok(());
        }
        Action::Forget(Visibility { id, confirm }) => {
            let result = Store::forget(&client.dir, &client.namespace, &id, confirm.as_deref())?;
            println!("{}", serde_json::json!({"ok":result}));
            return Ok(());
        }
        Action::Recover(Visibility { id, confirm }) => {
            let result = Store::recover(&client.dir, &client.namespace, &id, confirm.as_deref())?;
            println!("{}", serde_json::json!({"ok":result}));
            return Ok(());
        }
        Action::Export { archive } => {
            let count = Store::export_snapshot(&client.dir, &archive)?;
            println!("{count}");
            return Ok(());
        }
        Action::Restore {
            archive,
            #[cfg(feature = "e5")]
            e5,
        } => {
            #[cfg(feature = "e5")]
            let count = match e5 {
                Some(paths) => Store::restore_snapshot(&archive, &client.dir, load_e5(&paths)?)?,
                None => Store::restore_snapshot(&archive, &client.dir, Hashed)?,
            };
            #[cfg(not(feature = "e5"))]
            let count = Store::restore_snapshot(&archive, &client.dir, Hashed)?;
            println!("{count}");
            return Ok(());
        }
        Action::Serve {
            #[cfg(feature = "e5")]
            e5,
            #[cfg(feature = "e5")]
            reuse_passages_from,
        } => {
            #[cfg(feature = "e5")]
            let store = match (e5, reuse_passages_from) {
                (Some(paths), Some(source)) => {
                    Store::open_reusing_passages(&client.dir, load_e5(&paths)?, &source)?
                }
                (Some(paths), None) => Store::open(&client.dir, load_e5(&paths)?)?,
                (None, _) => Store::open(&client.dir, Hashed)?,
            };
            #[cfg(not(feature = "e5"))]
            let store = Store::open(&client.dir, Hashed)?;
            return ipc::serve(
                &client.dir,
                args.idle_seconds.map(Duration::from_secs),
                store,
            )
            .await;
        }
        #[cfg(feature = "e5")]
        Action::Reindex { e5, .. } => {
            if client.namespace != "default" {
                return Err("reindex applies to all namespaces".into());
            }
            let count = match e5 {
                Some(paths) => Store::reindex(&client.dir, load_e5(&paths)?)?,
                None => Store::reindex(&client.dir, Hashed)?,
            };
            println!("{}", serde_json::json!({"ok":{"indexed":count}}));
            return Ok(());
        }
        Action::Mcp => return mcp::start(client).await,
        Action::Observe => Operation::Observe(input()?),
        Action::Derive => Operation::Derive(input()?),
        Action::Revise => Operation::Revise(input()?),
        Action::Recall(args) => Operation::Recall(args),
        Action::Score(args) => Operation::Score(args),
        Action::Context(args) => Operation::Context(args),
        Action::Timeline(args) => Operation::Timeline(args),
        Action::Discover(args) => Operation::Discover(args),
        Action::Review(arg) => Operation::Review(arg),
        Action::Get { id } => Operation::Get(ById { id }),
        Action::Resolve { key } => Operation::Resolve(Resolve { key }),
        Action::History { id } => Operation::History(ById { id }),
        Action::Impact { id } => Operation::Impact(ById { id }),
        Action::Explain { id } => Operation::Explain(ById { id }),
    };
    let reply = client.call(op).await?;
    println!("{}", serde_json::to_string(&reply)?);
    if matches!(reply, Reply::Error(_)) {
        return Err("operation rejected".into());
    }
    Ok(())
}
