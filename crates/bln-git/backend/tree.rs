use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};

use super::command::{Blobs, Git};
use super::{MIB, oid, path_valid, selected};
use crate::{Config, Content, File};

const FILES: usize = 4096;
const MAX_BLOB: usize = 4 * MIB;

pub(super) struct Reader {
    blobs: Blobs,
    remaining: usize,
}

impl Reader {
    pub fn new(git: &Git) -> Result<Self> {
        Ok(Self {
            blobs: git.blobs()?,
            remaining: 32 * MIB,
        })
    }

    pub fn files(
        &mut self,
        git: &Git,
        config: &Config,
        tree: &str,
    ) -> Result<BTreeMap<String, File>> {
        let listing = git.run(&["ls-tree", "-rlz", "--full-tree", tree, "--"], 4 * MIB)?;
        let mut files = BTreeMap::new();
        for entry in std::str::from_utf8(&listing)
            .context("Git file names must be UTF-8")?
            .split_terminator('\0')
        {
            let (metadata, path) = entry.split_once('\t').context("invalid Git tree record")?;
            if !selected(config, path) {
                continue;
            }
            ensure!(path_valid(path), "unsupported Git file name");
            ensure!(files.len() < FILES, "more than {FILES} published files");
            let file = self
                .file(metadata)
                .with_context(|| format!("cannot read selected file {path}"))?;
            ensure!(
                files.insert(path.to_owned(), file).is_none(),
                "duplicate Git path"
            );
        }
        Ok(files)
    }

    pub fn pins(
        &mut self,
        git: &Git,
        config: &Config,
        tip: &str,
        files: &BTreeMap<String, File>,
    ) -> Result<BTreeMap<(String, String), File>> {
        let mut pinned = BTreeMap::new();
        for pin in &config.pins {
            if pin.commit == tip {
                ensure!(
                    files.contains_key(&pin.path),
                    "missing pinned file at selected commit"
                );
                continue;
            }
            ensure!(
                git.resolve(&pin.commit, "commit")? == pin.commit,
                "expected pinned commit ID"
            );
            git.run(&["merge-base", "--is-ancestor", &pin.commit, tip], 0)
                .context("pinned revision must be an available ancestor of the selected commit")?;
            let spec = format!(":(literal){}", pin.path);
            let listing = git.run(
                &["ls-tree", "-lz", "--full-tree", &pin.commit, "--", &spec],
                4096,
            )?;
            let (metadata, name) = std::str::from_utf8(&listing)?
                .split_once('\t')
                .context("missing pinned Git path")?;
            ensure!(
                name.strip_suffix('\0') == Some(&pin.path),
                "ambiguous pinned Git path"
            );
            pinned.insert((pin.commit.clone(), pin.path.clone()), self.file(metadata)?);
        }
        Ok(pinned)
    }

    fn file(&mut self, metadata: &str) -> Result<File> {
        let fields = metadata.split_ascii_whitespace().collect::<Vec<_>>();
        let [mode, kind, id, length] = fields.as_slice() else {
            bail!("invalid Git entry metadata")
        };
        ensure!(oid(id), "invalid blob ID");
        let (size, content) = match (*mode, *kind) {
            ("160000", "commit") => (0, Content::Submodule),
            ("120000", "blob") => (length.parse()?, Content::Symlink),
            ("100644" | "100755", "blob") => {
                let size = length
                    .parse::<usize>()
                    .context("missing or invalid Git blob")?;
                (size as u64, self.content(id, size)?)
            }
            _ => bail!("unsupported Git tree entry"),
        };
        Ok(File {
            oid: id.to_string(),
            size,
            mode: mode.to_string(),
            content,
        })
    }

    fn content(&mut self, id: &str, size: usize) -> Result<Content> {
        if size > MAX_BLOB {
            return Ok(Content::Large);
        }
        self.remaining = self
            .remaining
            .checked_sub(size)
            .context("Git blobs exceed 32 MiB")?;
        let body = self.blobs.read(id, size)?;
        if body.starts_with(b"version https://git-lfs.github.com/spec/v1\n") {
            return Ok(Content::Lfs);
        }
        if body.contains(&0) {
            return Ok(Content::Binary(body));
        }
        Ok(match String::from_utf8(body) {
            Ok(text) => Content::Text(text),
            Err(error) => Content::Binary(error.into_bytes()),
        })
    }
}
