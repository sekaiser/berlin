//! Read local objects by ID. Never let a missing source fall through to a
//! containing repository, a network fetch, or an ambient Git configuration.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use anyhow::{Context, Result, ensure};

pub(super) struct Git(pub PathBuf);

impl Git {
    pub fn open(path: &Path) -> Result<Self> {
        let root = path
            .canonicalize()
            .context("missing Git source directory")?;
        let dot = root.join(".git");
        let dir = if dot.try_exists()? { dot } else { root };
        ensure!(
            dir.symlink_metadata()?.is_dir() && dir.join("HEAD").is_file(),
            "expected a local checkout or bare Git repository"
        );
        for name in ["objects", "refs"] {
            ensure!(
                dir.join(name).symlink_metadata()?.is_dir(),
                "expected a self-contained Git repository"
            );
        }
        for name in [
            "commondir",
            "objects/info/alternates",
            "objects/info/http-alternates",
        ] {
            ensure!(
                !dir.join(name).try_exists()?,
                "shared Git object stores are unsupported"
            );
        }
        Ok(Self(dir))
    }

    fn command(&self) -> Command {
        let mut git = Command::new("git");
        git.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_GRAFT_FILE", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .current_dir(&self.0)
            .arg("--git-dir")
            .arg(&self.0)
            .args(["--no-replace-objects", "--no-lazy-fetch", "--no-pager"])
            .args(["-c", "core.bare=true", "-c", "core.fsmonitor=false"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.attributesFile=/dev/null",
            ])
            .args([
                "-c",
                "core.bigFileThreshold=4m",
                "-c",
                "diff.renameLimit=200",
            ])
            .args([
                "-c",
                "core.ignoreCase=false",
                "-c",
                "core.precomposeUnicode=false",
            ])
            .args([
                "-c",
                "core.quotePath=true",
                "-c",
                "diff.suppressBlankEmpty=false",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Git diagnostics can contain local paths and excluded object names.
            .stderr(Stdio::null());
        git
    }

    pub fn run(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        let mut child = self
            .command()
            .args(args)
            .spawn()
            .context("cannot start Git")?;
        let mut output = Vec::new();
        let result = child
            .stdout
            .take()
            .unwrap()
            .take(limit as u64 + 1)
            .read_to_end(&mut output);
        if result.is_err() || output.len() > limit {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        ensure!(
            output.len() <= limit,
            "Git {} exceeded {limit} bytes",
            args[0]
        );
        ensure!(
            status.success(),
            "Git {} failed. Check local object availability and Git version",
            args[0]
        );
        Ok(output)
    }

    pub fn selected_commit(&self, selector: &str) -> Result<String> {
        if super::oid(selector) {
            let commit = self.resolve(selector, "commit")?;
            ensure!(commit == selector, "expected a commit object ID");
            return Ok(commit);
        }
        // --verify requires an exact name. rev-parse alone can fall back to
        // refs/tags/refs/heads/foo when refs/heads/foo is missing.
        let bytes = self.run(&["show-ref", "--hash", "--verify", "--", selector], 65)?;
        self.resolve(std::str::from_utf8(&bytes)?.trim_end(), "commit")
    }

    pub fn resolve(&self, selector: &str, kind: &str) -> Result<String> {
        let spec = format!("{selector}^{{{kind}}}");
        let bytes = self.run(&["rev-parse", "--verify", "--end-of-options", &spec], 65)?;
        let oid = std::str::from_utf8(&bytes)?.trim_end();
        ensure!(super::oid(oid), "invalid Git object ID");
        Ok(oid.to_owned())
    }

    pub fn blobs(&self) -> Result<Blobs> {
        let mut child = self
            .command()
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .spawn()?;
        let output = BufReader::new(child.stdout.take().unwrap());
        Ok(Blobs { child, output })
    }
}

/// One request in flight. Compare the header before reading the bounded body.
pub(super) struct Blobs {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Blobs {
    pub fn read(&mut self, oid: &str, size: usize) -> Result<Vec<u8>> {
        writeln!(self.child.stdin.as_mut().unwrap(), "{oid}")?;
        let expected = format!("{oid} blob {size}\n");
        let mut header = Vec::new();
        self.output
            .by_ref()
            .take(128)
            .read_until(b'\n', &mut header)?;
        ensure!(
            header == expected.as_bytes(),
            "Git blob unavailable or inconsistent"
        );
        let mut body = vec![0; size + 1];
        self.output.read_exact(&mut body)?;
        ensure!(body.pop() == Some(b'\n'), "invalid Git blob framing");
        Ok(body)
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
