mod archive;
mod command;
mod history;
mod tree;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use url::Url;

use self::command::Git;
use crate::{Config, Snapshot};

const MIB: usize = 1024 * 1024;
const COMMITS: usize = 256;

fn oid(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn path_valid(path: &str) -> bool {
    !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.eq_ignore_ascii_case(".git"))
}

fn selected(config: &Config, path: &str) -> bool {
    let matches = |s: &String| {
        path == s
            || path
                .strip_prefix(s)
                .is_some_and(|tail| tail.starts_with('/'))
    };
    (config.include.is_empty() || config.include.iter().any(matches))
        && !config.exclude.iter().any(matches)
}

fn selector(value: &str) -> bool {
    if oid(value) {
        return true;
    }
    let named = value.starts_with("refs/heads/") || value.starts_with("refs/tags/");
    named
        && path_valid(value)
        && !value.contains([' ', '~', '^', ':', '?', '*', '['])
        && !value.contains("..")
        && !value.contains("@{")
        && !value.ends_with('.')
        && !value
            .split('/')
            .any(|s| s.starts_with('.') || s.ends_with(".lock"))
}

fn clone_url(value: &str) -> Result<()> {
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "public Git clone URL must be HTTPS without credentials, query or fragment"
    );
    Ok(())
}

/// Check declarative settings without consulting Git or the filesystem.
pub fn validate(config: &Config) -> Result<()> {
    ensure!(
        !config.id.is_empty()
            && config.id.len() <= 80
            && config
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Git ID must be an ASCII slug of 1–80 characters"
    );
    ensure!(
        selector(&config.revision),
        "Git revision must be refs/heads/…, refs/tags/… or a full commit ID"
    );
    ensure!(
        config.history <= COMMITS,
        "Git first-parent history limit is {COMMITS}"
    );
    if let Some(url) = &config.clone_url {
        clone_url(url)?;
    }
    validate_paths(config)
}

fn validate_paths(config: &Config) -> Result<()> {
    let paths = config.include.iter().chain(&config.exclude);
    ensure!(
        paths.clone().count() <= 128 && config.pins.len() <= 128,
        "too many Git selectors"
    );
    for path in paths {
        ensure!(
            path.len() <= 512 && path_valid(path),
            "invalid Git path selector"
        );
    }
    let mut pins = BTreeSet::new();
    for pin in &config.pins {
        ensure!(
            oid(&pin.commit) && path_valid(&pin.path),
            "expected pinned Git commit and relative path"
        );
        ensure!(
            selected(config, &pin.path),
            "pinned Git file is outside the publication scope"
        );
        ensure!(
            pins.insert((&pin.commit, &pin.path)),
            "duplicate pinned Git file"
        );
    }
    Ok(())
}

/// Watch the administrative directory so atomic ref updates and packed refs
/// survive replacement. Pinned publications without tag selection are static.
pub fn watch_paths(path: &Path, config: &Config) -> Result<Vec<PathBuf>> {
    let git = Git::open(path)?;
    Ok(if config.tags || !oid(&config.revision) {
        vec![git.0]
    } else {
        Vec::new()
    })
}

/// Resolve the input once. All subsequent Git operations consume immutable IDs.
pub fn capture(path: &Path, config: &Config) -> Result<Snapshot> {
    validate(config)?;
    let git = Git::open(path)?;
    let commit = git
        .selected_commit(&config.revision)
        .context("cannot resolve selected Git commit")?;
    materialize(&git, config, commit)
}

fn materialize(git: &Git, config: &Config, commit: String) -> Result<Snapshot> {
    let tree = git.resolve(&commit, "tree")?;
    let (history, truncated) = history::commits(git, config, &commit)?;
    let tags = history::tags(git, config, &commit, &history)?;
    let mut data = tree::Reader::new(git)?;
    let files = data.files(git, config, &tree)?;
    let pinned = data.pins(git, config, &commit, &files)?;
    let archive = config.archive.then(|| archive::tar(&files)).transpose()?;
    Ok(Snapshot {
        config: config.clone(),
        commit,
        tree,
        files,
        pinned,
        history,
        truncated,
        tags,
        archive,
    })
}

#[cfg(test)]
#[path = "tests/contract/snapshots.rs"]
mod tests;
