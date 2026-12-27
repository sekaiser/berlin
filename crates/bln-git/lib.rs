//! A publication snapshot contains only explicitly selected Git objects.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod backend;
pub use backend::{capture, validate, watch_paths};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub id: String,
    pub revision: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub history: usize,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub authors: bool,
    #[serde(default)]
    pub messages: bool,
    #[serde(default)]
    pub tags: bool,
    #[serde(default)]
    pub archive: bool,
    #[serde(default)]
    pub clone_url: Option<String>,
    #[serde(default)]
    pub pins: Vec<Pin>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub commit: String,
    pub path: String,
}

#[derive(Debug)]
pub struct Snapshot {
    pub config: Config,
    pub commit: String,
    pub tree: String,
    pub files: BTreeMap<String, File>,
    pub pinned: BTreeMap<(String, String), File>,
    pub history: Vec<Commit>,
    pub truncated: bool,
    pub tags: Vec<Tag>,
    pub archive: Option<Vec<u8>>,
}
#[derive(Debug)]
pub struct File {
    pub oid: String,
    pub size: u64,
    pub mode: String,
    pub content: Content,
}
#[derive(Debug)]
pub enum Content {
    Text(String),
    Binary(Vec<u8>),
    Large,
    Symlink,
    Submodule,
    Lfs,
}
#[derive(Debug, Serialize)]
pub struct Commit {
    pub oid: String,
    pub parents: Vec<String>,
    pub date: String,
    pub author: Option<String>,
    pub message: Option<String>,
    pub diff: String,
}
#[derive(Debug, Serialize)]
pub struct Tag {
    pub name: String,
    pub commit: String,
}
