use crate::{
    args::state::{Action, Change, Query},
    project::Project,
    tasks::state,
};
use anyhow::Error;
use serde_json::Value;
use std::path::PathBuf;

pub fn run(action: Action, files: Vec<PathBuf>) -> Result<(), Error> {
    let project = super::release::sealed_project(files)?;
    let value = match action {
        Action::Status => state::status(&project)?,
        Action::Change(change) => {
            apply_change(&project, change)?;
            state::status(&project)?
        }
        Action::Query(query) => query_state(&state::Store::open(project.root())?, query)?,
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn apply_change(project: &Project, change: Change) -> Result<(), Error> {
    match change {
        Change::Migrate => state::migrate(project),
        Change::IndexReleases => state::documents::index(project),
        Change::Backup { path } => state::backup(project, &project.root().join(path)),
        Change::Restore { path } => state::restore(project, &project.root().join(path)),
    }
}

fn query_state(store: &state::Store, query: Query) -> Result<Value, Error> {
    match query {
        Query::ReleaseAttempts { pipeline, limit } => {
            store.release_attempts(pipeline.as_deref(), limit.into())
        }
        Query::ReleaseAttempt { id } => store.release_attempt(id),
        Query::MetricDefinitions { limit } => store.metric_definitions(limit.into()),
        Query::Metrics { document, limit } => store.metrics(document.as_deref(), limit.into()),
        Query::Documents { limit } => store.documents(limit.into()),
        Query::Document { id, limit } => store.document(&id, limit.into()),
        Query::Builds { pipeline, limit } => store.builds(pipeline.as_deref(), limit.into()),
        Query::Build { id } => store.build(id),
    }
}
