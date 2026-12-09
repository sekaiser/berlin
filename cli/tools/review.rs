use crate::{
    args::review::{Action, Edit, Query},
    project::Project,
    tasks::{
        review::{self, Brief, EditorialBrief, Event, Response, Session, Snapshot, Step, View},
        state::Store,
    },
};
use anyhow::{Error, bail};
use std::path::{Path, PathBuf};

pub fn run(action: Action, files: Vec<PathBuf>) -> Result<(), Error> {
    if !files.is_empty() {
        bail!(
            "article review does not evaluate pipelines; pass the authored article path instead of --pipeline-file"
        );
    }
    let project = Project::load(vec![])?;
    let root = project.root();
    // Review must not run output recovery or touch preview/release output.
    match action {
        Action::Query(query) => run_query(query, &Store::open(root)?),
        Action::Edit(edit) => review::with_lock(root, || {
            let store = Store::open(root)?;
            print_status(&apply_edit(edit, &store, root)?)
        }),
    }
}

fn run_query(query: Query, store: &Store) -> Result<(), Error> {
    match query {
        Query::List { document, limit } => print_json(&store.reviews(document.as_deref(), limit)?),
        Query::Show { id, json: false } => {
            println!("{}", review::packet::display(&store.review(id)?));
            Ok(())
        }
        Query::Show { id, json: true } => print_status(&store.review(id)?),
        Query::Packet(id) => print_json(&review::packet::packet(&store.review(id)?)?),
    }
}

fn print_status(view: &View) -> Result<(), Error> {
    print_json(&review::packet::status(view))
}

fn print_json(value: &impl serde::Serialize) -> Result<(), Error> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn apply_edit(edit: Edit, store: &Store, root: &Path) -> Result<View, Error> {
    match edit {
        Edit::Start {
            article,
            audience,
            goal,
            thesis,
            prerequisites,
            editorial_brief,
        } => start_review(
            store,
            root,
            article,
            Brief {
                audience,
                goal,
                thesis,
                prerequisites,
            },
            editorial_brief,
        ),
        Edit::Record { id, file } => {
            let text = review::read_text(&root.join(file), review::RECORD_LIMIT as u64)?;
            store.append_review(
                id,
                Event::Report {
                    report: serde_json::from_str(&text)?,
                },
            )
        }
        Edit::Respond {
            id,
            finding,
            disposition,
            response,
            evidence,
        } => store.append_review(
            id,
            Event::Respond {
                step: current_step(store, id)?,
                response: Response {
                    finding,
                    disposition,
                    response,
                    evidence,
                },
            },
        ),
        Edit::Advance { id, reflection } => store.append_review(
            id,
            Event::Advance {
                step: current_step(store, id)?,
                reflection,
            },
        ),
    }
}

fn start_review(
    store: &Store,
    root: &Path,
    article: PathBuf,
    brief: Brief,
    editorial_brief: Option<PathBuf>,
) -> Result<View, Error> {
    let snapshot = Snapshot::capture(&root.join(article))?;
    let editorial_brief = editorial_brief
        .map(|path| EditorialBrief::capture(&root.join(path)))
        .transpose()?;
    let id = store.start_review(Session {
        schema_version: if editorial_brief.is_some() { 2 } else { 1 },
        snapshot,
        brief,
        editorial_brief,
    })?;
    store.review(id)
}

fn current_step(store: &Store, id: i64) -> Result<Step, Error> {
    store
        .review(id)?
        .current_step()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("review already completed"))
}
