use clap::{ArgMatches, Command, FromArgMatches, Subcommand};
use std::path::PathBuf;

#[derive(Clone, Debug, Eq, PartialEq, Subcommand)]
pub enum Action {
    /// Inspect backend and verify database integrity
    #[command(display_order = 2)]
    Status,
    #[command(flatten)]
    Change(Change),
    #[command(flatten)]
    Query(Query),
}

#[derive(Clone, Debug, Eq, PartialEq, Subcommand)]
pub enum Change {
    /// Validate and import JSON history; activate SQLite without deleting originals
    #[command(display_order = 1)]
    Migrate,
    /// Verify and index sealed bundles; no remote I/O
    #[command(display_order = 7)]
    IndexReleases,
    /// Create a consistent database snapshot; destination must not exist
    #[command(display_order = 12)]
    Backup {
        #[arg(value_name = "path")]
        path: PathBuf,
    },
    /// Restore a validated snapshot into a project without a database
    #[command(display_order = 13)]
    Restore {
        #[arg(value_name = "path")]
        path: PathBuf,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Subcommand)]
pub enum Query {
    /// List captured release preparations, newest first
    #[command(display_order = 3)]
    ReleaseAttempts {
        #[arg(long, value_name = "pipeline")]
        pipeline: Option<String>,
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// Inspect captured inputs and a sealed-release association
    #[command(display_order = 4)]
    ReleaseAttempt {
        #[arg(value_name = "id", value_parser = positive_id())]
        id: i64,
    },
    /// Inspect registered metric definitions; no collection
    #[command(display_order = 5)]
    MetricDefinitions {
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// Inspect recorded metric observations; no collection or imports
    #[command(display_order = 6)]
    Metrics {
        #[arg(long, value_name = "document")]
        document: Option<String>,
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// List document identities observed in sealed releases
    #[command(display_order = 8)]
    Documents {
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// Inspect a document's sealed revisions and recorded publications
    #[command(display_order = 9)]
    Document {
        #[arg(value_name = "id")]
        id: String,
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// List recent build attempts, newest first
    #[command(display_order = 10)]
    Builds {
        #[arg(long, value_name = "pipeline")]
        pipeline: Option<String>,
        #[arg(long, value_name = "limit", default_value_t = 20, value_parser = history_limit())]
        limit: u16,
    },
    /// Inspect a build receipt and observed catalog
    #[command(display_order = 11)]
    Build {
        #[arg(value_name = "id", value_parser = positive_id())]
        id: i64,
    },
}

pub(super) fn command() -> Command {
    Action::augment_subcommands(
        Command::new("state")
            .about("Manage the local SQLite lifecycle store; no remote I/O")
            .subcommand_required(true),
    )
}

fn history_limit() -> clap::builder::RangedI64ValueParser<u16> {
    clap::value_parser!(u16).range(1..=1000)
}

fn positive_id() -> clap::builder::RangedI64ValueParser<i64> {
    clap::value_parser!(i64).range(1..)
}

pub(super) fn parse(args: &ArgMatches) -> Action {
    Action::from_arg_matches(args).expect("state arguments have been validated by Clap")
}
