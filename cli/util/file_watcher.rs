// Portions adapted from Deno.
// Copyright 2018-2023 the Deno authors. All rights reserved. MIT license.
// See cli/THIRD_PARTY_NOTICES.txt in the repository (THIRD_PARTY_NOTICES.txt
// in the CLI package) for the applicable permission and copyright notice.

use std::collections::HashSet;
use std::future::Future;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use anyhow::Error;
use log::info;
use notify::RecommendedWatcher;
use notify::RecursiveMode;
use notify::Watcher;
use notify::event::{EventKind, ModifyKind};
use tokio::select;
use tokio::sync::mpsc;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::sleep;

use crate::colors;

const CLEAR_SCREEN: &str = "\x1B[H\x1B[2J\x1B[3J";
const DEBOUNCE_INTERVAL: Duration = Duration::from_millis(1000);

struct DebouncedReceiver {
    received_paths: HashSet<PathBuf>,
    receiver: UnboundedReceiver<notify::Result<Vec<PathBuf>>>,
}

impl DebouncedReceiver {
    fn new_with_sender() -> (mpsc::UnboundedSender<notify::Result<Vec<PathBuf>>>, Self) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (
            sender,
            Self {
                receiver,
                received_paths: HashSet::new(),
            },
        )
    }

    async fn recv(&mut self) -> notify::Result<Option<Vec<PathBuf>>> {
        if self.received_paths.is_empty() {
            let Some(paths) = self.receiver.recv().await else {
                return Ok(None);
            };
            self.received_paths.extend(paths?);
        }
        loop {
            select! {
                paths = self.receiver.recv() => match paths {
                    Some(paths) => self.received_paths.extend(paths?),
                    None => return Ok(None),
                },
                _ = sleep(DEBOUNCE_INTERVAL) => {
                    return Ok(Some(self.received_paths.drain().collect()));
                }
            }
        }
    }
}

pub struct PrintConfig {
    banner: &'static str,
    job_name: &'static str,
    clear_screen: bool,
}

impl PrintConfig {
    pub fn new(banner: &'static str, job_name: &'static str, clear_screen: bool) -> Self {
        Self {
            banner,
            job_name,
            clear_screen,
        }
    }

    fn started(&self) {
        info!(
            "{} {} started.",
            colors::intense_blue(self.banner),
            self.job_name
        );
    }

    fn changed(&self, paths: &[PathBuf]) {
        let message = paths
            .first()
            .map(|path| format!("Rebuilding after change to {path:?}"))
            .unwrap_or_else(|| "Rebuilding after file change".into());
        info!(
            "{} {}",
            colors::intense_blue(self.banner),
            colors::gray(message)
        );
    }

    fn finished(&self, success: bool) {
        info!(
            "{} {} {}. Watching for changes...",
            colors::intense_blue(self.banner),
            self.job_name,
            if success { "finished" } else { "failed" }
        );
    }

    fn clear_terminal(&self) {
        if self.clear_screen && std::io::stderr().is_terminal() {
            eprint!("{CLEAR_SCREEN}");
        }
    }
}

pub async fn watch_recv<O, F>(
    paths_to_watch: impl Fn() -> Result<Vec<PathBuf>, Error>,
    print_config: PrintConfig,
    ignore_path: impl Fn(&std::path::Path) -> bool + Send + 'static,
    mut operation: O,
) -> Result<(), Error>
where
    O: FnMut(Option<Vec<PathBuf>>) -> Result<F, Error>,
    F: Future<Output = Result<(), Error>>,
{
    let (event_tx, mut events) = DebouncedReceiver::new_with_sender();
    let mut watcher = new_watcher(event_tx, ignore_path)?;
    let mut watched_paths = HashSet::new();
    sync_paths_to_watcher(&mut watcher, &paths_to_watch()?, &mut watched_paths)?;
    let mut changed_paths: Option<Vec<PathBuf>> = None;

    print_config.started();
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        refresh_paths(&mut watcher, &paths_to_watch, &mut watched_paths)?;
        if let Some(paths) = &changed_paths {
            print_config.changed(paths);
        }
        let success = wait_for_operation(operation(changed_paths.take())?).await?;
        print_config.finished(success);

        changed_paths = select! {
            paths = events.recv() => paths?,
            _ = &mut shutdown => return Ok(()),
        };

        print_config.clear_terminal();
    }
}

fn refresh_paths(
    watcher: &mut RecommendedWatcher,
    paths_to_watch: impl Fn() -> Result<Vec<PathBuf>, Error>,
    watched: &mut HashSet<PathBuf>,
) -> Result<(), Error> {
    // Keep previous subscriptions on invalid edits so repairing the pipeline
    // still triggers a build.
    match paths_to_watch() {
        Ok(paths) => sync_paths_to_watcher(watcher, &paths, watched),
        Err(error) => {
            log::warn!("Unable to refresh watch paths: {error}");
            Ok(())
        }
    }
}

async fn wait_for_operation(
    future: impl Future<Output = Result<(), Error>>,
) -> Result<bool, Error> {
    match future.await {
        Ok(()) => Ok(true),
        Err(error) if error.is::<super::process::Interrupted>() => Err(error),
        Err(error) => {
            eprintln!(
                "{}: {}",
                colors::red_bold("error"),
                format!("{error:#}").trim_start_matches("error: ")
            );
            Ok(false)
        }
    }
}

fn new_watcher(
    sender: mpsc::UnboundedSender<notify::Result<Vec<PathBuf>>>,
    ignore_path: impl Fn(&std::path::Path) -> bool + Send + 'static,
) -> Result<RecommendedWatcher, Error> {
    Ok(Watcher::new(
        move |result: notify::Result<notify::Event>| {
            let paths = match result {
                Ok(event) if changes_source(event.kind) => {
                    let paths = event
                        .paths
                        .into_iter()
                        .filter(|path| !ignore_path(path))
                        .collect::<Vec<_>>();
                    (!paths.is_empty()).then_some(Ok(paths))
                }
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            };
            if let Some(paths) = paths {
                let _ = sender.send(paths);
            }
        },
        Default::default(),
    )?)
}

fn changes_source(kind: EventKind) -> bool {
    // Access and metadata notifications are not edits to publishing inputs.
    matches!(
        kind,
        EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any)
    )
}

fn sync_paths_to_watcher(
    watcher: &mut RecommendedWatcher,
    paths: &[PathBuf],
    watched_paths: &mut HashSet<PathBuf>,
) -> Result<(), Error> {
    let desired = paths.iter().cloned().collect::<HashSet<_>>();
    // Add replacements before retiring prior subscriptions. A failed new watch
    // must not discard the paths that let the user repair invalid configuration.
    for path in desired.difference(watched_paths) {
        watcher
            .watch(path, RecursiveMode::Recursive)
            .map_err(Error::from)
            .with_context(|| format!("Unable to watch {}", path.display()))?;
    }
    let obsolete = watched_paths
        .difference(&desired)
        .cloned()
        .collect::<Vec<_>>();
    for path in obsolete {
        match watcher.unwatch(&path) {
            Ok(()) => {}
            Err(error) if matches!(error.kind, notify::ErrorKind::WatchNotFound) => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Unable to stop watching {}", path.display()));
            }
        }
    }
    *watched_paths = desired;
    log::debug!("Watching paths: {:?}", watched_paths);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind, RemoveKind, RenameMode};

    #[test]
    fn source_edits_trigger_builds_but_asset_access_and_metadata_do_not() {
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
        ] {
            assert!(changes_source(kind));
        }
        for kind in [
            EventKind::Access(AccessKind::Read),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended)),
        ] {
            assert!(!changes_source(kind));
        }
    }
}
