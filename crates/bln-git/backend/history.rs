use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};

use super::command::Git;
use super::{COMMITS, MIB, oid};
use crate::{Commit, Config, Tag};

pub(super) fn commits(git: &Git, config: &Config, tip: &str) -> Result<(Vec<Commit>, bool)> {
    if config.history == 0 && !config.complete {
        return Ok((Vec::new(), false));
    }
    ensure!(
        git.run(&["rev-parse", "--is-shallow-repository"], 16)? == b"false\n",
        "Git history requires a non-shallow repository"
    );
    let limit = if config.history == 0 {
        COMMITS
    } else {
        config.history
    };
    let mut commits = metadata(git, config, tip, limit + 1)?;
    let truncated = commits.len() > limit;
    ensure!(
        !config.complete || !truncated,
        "complete Git history exceeds {limit} commits"
    );
    commits.truncate(limit);
    let mut budget = 16 * MIB;
    for commit in &mut commits {
        let diff = diff(git, config, commit, budget.min(4 * MIB))?;
        budget = budget
            .checked_sub(diff.len())
            .context("Git diffs exceed 16 MiB")?;
        commit.diff = diff;
    }
    Ok((commits, truncated))
}

fn metadata(git: &Git, config: &Config, tip: &str, count: usize) -> Result<Vec<Commit>> {
    let author = if config.authors { "%an" } else { "" };
    let subject = if config.messages { "%s" } else { "" };
    let format = format!("--format=%H%x00%P%x00%as%x00{author}%x00{subject}");
    let log = git.run(
        &[
            "log",
            "--first-parent",
            "--no-show-signature",
            "--no-color",
            "--no-decorate",
            "--no-notes",
            "--no-patch",
            "--encoding=UTF-8",
            "-z",
            &format!("--max-count={count}"),
            &format,
            tip,
            "--",
        ],
        2 * MIB,
    )?;
    let fields: Vec<_> = log
        .strip_suffix(&[0])
        .context("incomplete Git log")?
        .split(|byte| *byte == 0)
        .collect();
    let mut commits = Vec::new();
    for row in fields.chunks(5) {
        commits.push(parse_commit(row)?);
    }
    ensure!(
        commits.first().is_some_and(|c| c.oid == tip),
        "missing selected Git commit"
    );
    Ok(commits)
}

fn parse_commit(fields: &[&[u8]]) -> Result<Commit> {
    let [id, parents, date, author, message] = fields else {
        anyhow::bail!("invalid Git log record")
    };
    let id = std::str::from_utf8(id)?;
    let parents: Vec<_> = std::str::from_utf8(parents)?
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    ensure!(
        oid(id) && parents.iter().all(|id| oid(id)),
        "invalid Git history IDs"
    );
    let optional =
        |text: &[u8]| (!text.is_empty()).then(|| String::from_utf8_lossy(text).into_owned());
    Ok(Commit {
        oid: id.to_owned(),
        parents,
        date: std::str::from_utf8(date)?.to_owned(),
        author: optional(author),
        message: optional(message),
        diff: String::new(),
    })
}

/// Restrict both sides of the comparison *before* rename detection. A move
/// across the publication boundary becomes an addition or deletion.
fn diff(git: &Git, config: &Config, commit: &Commit, limit: usize) -> Result<String> {
    let mut args = vec![
        "diff-tree",
        "--root",
        "--no-commit-id",
        "-r",
        "-p",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-relative",
        "--full-index",
        "--find-renames=50%",
        "--diff-algorithm=myers",
        "--no-indent-heuristic",
        "--unified=3",
        "--inter-hunk-context=0",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--ignore-submodules=none",
        "--submodule=short",
        "-O/dev/null",
    ];
    if let Some(parent) = commit.parents.first() {
        args.push(parent);
    }
    args.extend([commit.oid.as_str(), "--"]);
    let selectors: Vec<_> = config
        .include
        .iter()
        .map(|s| format!(":(top,literal){s}"))
        .chain(
            config
                .exclude
                .iter()
                .map(|s| format!(":(top,literal,exclude){s}")),
        )
        .collect();
    args.extend(selectors.iter().map(String::as_str));
    let bytes = git
        .run(&args, limit)
        .with_context(|| format!("cannot generate diff for {}", commit.oid))?;
    let diff = String::from_utf8_lossy(&bytes);
    ensure!(diff.len() <= limit, "decoded Git patch exceeds byte budget");
    Ok(diff.into_owned())
}

pub(super) fn tags(git: &Git, config: &Config, tip: &str, commits: &[Commit]) -> Result<Vec<Tag>> {
    if !config.tags {
        return Ok(Vec::new());
    }
    let eligible: BTreeSet<_> = commits
        .iter()
        .map(|c| c.oid.as_str())
        .chain([tip])
        .collect();
    let mut tags = BTreeMap::new();
    let rows = git.run(
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname:strip=2)%00%(objectname)%00%(*objectname)%00%(*objecttype)",
            "refs/tags",
        ],
        MIB,
    )?;
    for row in std::str::from_utf8(&rows)?.lines() {
        let (name, id) = tag_target(git, row)?;
        if eligible.contains(id.as_str()) {
            tags.insert(name.to_owned(), id);
        }
    }
    // A selected tag has already been resolved. Even if it moves mid-build,
    // the tag page must continue to identify that exact input.
    if let Some(name) = config.revision.strip_prefix("refs/tags/") {
        tags.insert(name.to_owned(), tip.to_owned());
    }
    Ok(tags
        .into_iter()
        .map(|(name, commit)| Tag { name, commit })
        .collect())
}

fn tag_target<'a>(git: &Git, row: &'a str) -> Result<(&'a str, String)> {
    let fields = row.split('\0').collect::<Vec<_>>();
    let [name, object, peeled, kind] = fields.as_slice() else {
        anyhow::bail!("invalid tag target");
    };
    let id = match *kind {
        "" => object.to_string(),
        "tag" => git.resolve(peeled, "")?,
        _ => peeled.to_string(),
    };
    Ok((name, id))
}
