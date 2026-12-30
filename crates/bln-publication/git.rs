//! Route identity and public evidence for selected, immutable Git objects.
use berlin_git::{Content, Snapshot};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize)]
pub struct Citation {
    pub repository: String,
    pub commit: String,
    pub path: String,
    pub blob: String,
    pub first: usize,
    pub last: usize,
    pub document: String,
    pub anchor: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Tree(String),
    File { commit: String, path: String },
    Doc(String),
    History,
    Commit(String),
    Releases,
    Archive,
    Style,
}

pub fn route(repo: &Snapshot, page: &Page) -> String {
    let relative = match page {
        Page::Home => "index.html".into(),
        Page::Tree(dir) => directory_route(dir),
        Page::File { commit, path } => return file_route(repo, commit, path),
        Page::Doc(path) => format!("docs/{}.html", encode_path(path)),
        Page::History => "history/index.html".into(),
        Page::Commit(id) => format!("commit/{id}.html"),
        Page::Releases => "releases/index.html".into(),
        Page::Archive => format!("snapshot-{}.tar", repo.commit),
        Page::Style => "repository.css".into(),
    };
    prefixed(repo, &relative)
}

fn directory_route(dir: &str) -> String {
    if dir.is_empty() {
        "files/index.html".into()
    } else {
        format!("files/{}/index.html", encode_path(dir))
    }
}

fn prefixed(repo: &Snapshot, relative: &str) -> String {
    let prefix = &repo.config.prefix;
    if prefix.is_empty() {
        relative.to_owned()
    } else {
        format!("{prefix}/{relative}")
    }
}

pub fn file_route(repo: &Snapshot, commit: &str, path: &str) -> String {
    prefixed(repo, &format!("src/{commit}/{}.html", encode_path(path)))
}

// Keep lowercase portable names legible. Escape underscores too, so no literal
// filename can collide with an escape, even on a case-insensitive host.
fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_segment(part: &str) -> String {
    use std::fmt::Write;
    let mut name = String::new();
    for byte in part.bytes() {
        match byte {
            b'a'..=b'z' | b'0'..=b'9' | b'-' => name.push(char::from(byte)),
            b'.' if !name.is_empty() => name.push('.'),
            _ => write!(name, "_{byte:02x}").expect("writing to a String"),
        }
    }
    // A component ending in .html could be a directory named exactly
    // like a generated file. Reserve that suffix for generated leaves.
    if let Some(stem) = name.strip_suffix(".html") {
        name = format!("{stem}_2ehtml");
    }
    // Leave room for .html inside a portable filesystem component.
    if name.len() > 220 {
        return format!("_long_{}", crate::input_digest(part.as_bytes()));
    }
    name
}

pub fn is_doc(path: &str, file: &berlin_git::File) -> bool {
    matches!(&file.content, Content::Text(_))
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
        })
}

pub(crate) fn pages(
    repo: &Snapshot,
    mut add: impl FnMut(Page) -> crate::Result<()>,
) -> crate::Result<()> {
    for page in [
        Page::Home,
        Page::Tree(String::new()),
        Page::Style,
        Page::History,
        Page::Releases,
    ] {
        add(page)?;
    }
    if repo.archive.is_some() {
        add(Page::Archive)?;
    }
    for commit in &repo.history {
        add(Page::Commit(commit.oid.clone()))?;
    }
    tree_pages(repo, &mut add)?;
    for (commit, path) in repo.pinned.keys() {
        add(Page::File {
            commit: commit.clone(),
            path: path.clone(),
        })?;
    }
    Ok(())
}

fn tree_pages(
    repo: &Snapshot,
    add: &mut impl FnMut(Page) -> crate::Result<()>,
) -> crate::Result<()> {
    let mut dirs = BTreeSet::new();
    for (path, file) in &repo.files {
        for (i, _) in path.match_indices('/') {
            let dir = &path[..i];
            if dirs.insert(dir) {
                add(Page::Tree(dir.into()))?;
            }
        }
        if is_doc(path, file) {
            add(Page::Doc(path.clone()))?;
        }
        add(Page::File {
            commit: repo.commit.clone(),
            path: path.clone(),
        })?;
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Evidence {
    pub id: String,
    pub commit: String,
    pub tree: String,
    pub policy_digest: String,
    pub commits: Vec<String>,
    pub tags: Vec<(String, String)>,
    pub truncated: bool,
    pub pins: Vec<(String, String, String)>,
}
impl Evidence {
    pub fn from_snapshot(repo: &Snapshot) -> crate::Result<Self> {
        Ok(Self {
            id: repo.config.id.clone(),
            commit: repo.commit.clone(),
            tree: repo.tree.clone(),
            policy_digest: crate::fingerprint("git-policy/v1", &repo.config)?,
            commits: repo.history.iter().map(|c| c.oid.clone()).collect(),
            tags: repo
                .tags
                .iter()
                .map(|t| (t.name.clone(), t.commit.clone()))
                .collect(),
            truncated: repo.truncated,
            pins: repo
                .pinned
                .iter()
                .map(|((commit, path), file)| (commit.clone(), path.clone(), file.oid.clone()))
                .collect(),
        })
    }
    pub fn digest(&self) -> crate::Result<String> {
        crate::fingerprint("git-snapshot/v1", self)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_encoding_is_injective_under_case_folding() {
        let names = [
            "dir/a", "dir/A", "dir/_41", "dir/.git", "dir/Ä", "dir/%23", "dir/#", "dir/a b",
        ];
        let encoded = names.map(super::encode_path);
        assert_ne!(super::encode_path("x.html/a"), "x.html/a");
        assert_ne!(
            super::encode_path("x.html/a"),
            super::encode_path("x_2ehtml/a")
        );
        assert!(
            encoded
                .iter()
                .all(|route| crate::validate_site_route(route).is_ok())
        );
        assert_eq!(
            encoded
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            names.len()
        );
    }
}
