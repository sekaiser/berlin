use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::{TempDir, tempdir};

use crate::{Config, Content, Pin, capture, validate, watch_paths};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        // A pre-commit hook inherits the author of the real commit.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2020-03-01T10:00:00Z")
        .env("GIT_COMMITTER_DATE", "2020-03-01T10:00:00Z")
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit(path: &Path, message: &str) -> String {
    git(path, &["add", "-A"]);
    git(path, &["commit", "-qm", message]);
    git(path, &["rev-parse", "HEAD"])
}

fn project() -> (TempDir, Config, String) {
    let repo = tempdir().unwrap();
    let dir = repo.path();
    git(dir, &["init", "-qb", "main"]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/old.rs"), "fn old() {}\n").unwrap();
    fs::write(dir.join("secret"), "sensitive bytes\n").unwrap();
    let root = commit(dir, "root commit");
    let config = Config {
        id: "sample".into(),
        revision: "refs/heads/main".into(),
        exclude: vec!["secret".into()],
        ..Config::default()
    };
    (repo, config, root)
}

#[test]
fn branch_moves_between_resolution_and_reads() {
    let (repo, mut config, root) = project();
    let dir = repo.path();
    config.archive = true;
    config.history = 1;
    let handle = super::Git::open(dir).unwrap();
    let frozen = handle.selected_commit(&config.revision).unwrap();
    git(dir, &["mv", "src/old.rs", "src/new.rs"]);
    let second = commit(dir, "rename");
    fs::write(dir.join("src/new.rs"), "unstaged").unwrap();
    fs::write(dir.join("scratch"), "local").unwrap();
    let old = super::materialize(&handle, &config, frozen).unwrap();
    assert_eq!(old.commit, root);
    assert_eq!(old.history[0].oid, root);
    assert!(old.history[0].diff.contains("+fn old()"));
    assert!(!old.history[0].diff.contains("secret"));
    assert!(old.history[0].message.is_none() && old.history[0].author.is_none());
    assert_eq!(old.files.len(), 1);
    assert!(old.files.contains_key("src/old.rs"));
    config.pins.push(Pin {
        commit: root.clone(),
        path: "src/old.rs".into(),
    });
    let current = capture(dir, &config).unwrap();
    assert_eq!(current.commit, second);
    assert!(current.truncated);
    assert!(current.history[0].diff.contains("rename from src/old.rs"));
    assert_eq!(current.files.len(), 1);
    let pinned = &current.pinned[&(root.clone(), "src/old.rs".into())];
    assert_eq!(current.files["src/new.rs"].oid, pinned.oid);
    assert!(matches!(&pinned.content, Content::Text(t) if t == "fn old() {}\n"));
    config.revision = root;
    assert_eq!(old.archive, capture(dir, &config).unwrap().archive);
    assert!(watch_paths(dir, &config).unwrap().is_empty());
}

#[test]
fn first_parent_history_and_declared_tags() {
    let (repo, mut config, root) = project();
    let dir = repo.path();
    git(dir, &["tag", "-am", "release", "one"]);
    git(dir, &["switch", "-qc", "feature"]);
    fs::write(dir.join("src/new"), "second branch\n").unwrap();
    commit(dir, "feature");
    git(dir, &["tag", "feature-tag"]);
    git(dir, &["switch", "-q", "main"]);
    git(dir, &["merge", "--no-ff", "-m", "merge branch", "feature"]);
    git(dir, &["tag", "two"]);
    let default = capture(dir, &config).unwrap();
    assert!(default.tags.is_empty() && default.history.is_empty() && default.archive.is_none());
    config.complete = true;
    config.history = 1;
    assert!(capture(dir, &config).is_err());
    config.history = 2;
    config.messages = true;
    config.authors = true;
    config.tags = true;
    let snapshot = capture(dir, &config).unwrap();
    assert_eq!(snapshot.history.len(), 2);
    assert!(!snapshot.truncated);
    assert_eq!(snapshot.history[0].parents.len(), 2);
    assert_eq!(snapshot.history[0].parents[0], root);
    assert_eq!(snapshot.history[0].message.as_deref(), Some("merge branch"));
    assert_eq!(snapshot.history[0].author.as_deref(), Some("Tester"));
    assert!(snapshot.history[0].diff.contains("+second branch"));
    assert_eq!(snapshot.tags.len(), 2);
    assert_eq!(snapshot.tags[0].commit, root);
    assert_eq!(snapshot.tags[1].commit, snapshot.commit);
    config.revision = "refs/tags/one".into();
    assert_eq!(capture(dir, &config).unwrap().commit, root);
    assert_eq!(
        watch_paths(dir, &config).unwrap(),
        [dir.canonicalize().unwrap().join(".git")]
    );
}

#[test]
fn closed_scope_applies_to_pins_renames_and_archive() {
    let (repo, mut config, root) = project();
    let dir = repo.path();
    git(dir, &["mv", "src/old.rs", "hidden"]);
    fs::write(dir.join("src/a?.rs"), "yes").unwrap();
    fs::write(dir.join("src/ab.rs"), "no").unwrap();
    commit(dir, "private message");
    config.include.push("src".into());
    config.exclude.push("src/ab.rs".into());
    config.archive = true;
    config.complete = true;
    let snapshot = capture(dir, &config).unwrap();
    let diff = &snapshot.history[0].diff;
    assert!(diff.contains("deleted file") && diff.contains("src/a?.rs"));
    assert!(!diff.contains("hidden") && !diff.contains("ab.rs"));
    let archive = dir.join("test.tar");
    fs::write(&archive, snapshot.archive.unwrap()).unwrap();
    let contents = Command::new("tar")
        .arg("-tf")
        .arg(&archive)
        .output()
        .unwrap();
    assert!(contents.status.success());
    assert_eq!(contents.stdout, b"src/a?.rs\n");
    config.pins.push(Pin {
        commit: root,
        path: "secret".into(),
    });
    assert!(validate(&config).is_err());
}

#[test]
fn bare_and_incomplete_repositories() {
    let (repo, mut config, _) = project();
    let dir = repo.path();
    let clones = tempdir().unwrap();
    let base = clones.path();
    let source = dir.to_str().unwrap();
    git(base, &["clone", "-q", "--bare", source, "bare"]);
    let bare = base.join("bare");
    let snapshot = capture(&bare, &config).unwrap();
    let obj = &snapshot.files["src/old.rs"].oid;
    fs::remove_file(bare.join("objects").join(&obj[..2]).join(&obj[2..])).unwrap();
    assert!(capture(&bare, &config).is_err());
    git(
        base,
        &["clone", "-q", "--no-local", "--depth=1", source, "shallow"],
    );
    config.complete = true;
    assert!(capture(&base.join("shallow"), &config).is_err());
    assert!(capture(&dir.join("src"), &config).is_err());
}

#[test]
fn explicit_inputs_only() {
    let (_, mut config, _) = project();
    for spec in [
        "HEAD",
        "--help",
        "abcd",
        "refs/heads/a~1",
        "refs/remotes/origin/main",
        "refs/heads/../test",
    ] {
        config.revision = spec.into();
        assert!(validate(&config).is_err(), "{spec}");
    }
    config.revision = "refs/heads/main".into();
    config.clone_url = Some("https://example.test/berlin".into());
    assert!(validate(&config).is_ok());
    config.clone_url = Some("https://name:password@example.test/repo".into());
    assert!(validate(&config).is_err());
    config.clone_url = None;
    config.history = super::COMMITS + 1;
    assert!(validate(&config).is_err());
}

#[cfg(unix)]
#[test]
fn special_entries_are_inert_and_filters_never_run() {
    use std::os::unix::fs::symlink;
    let (repo, mut config, root) = project();
    let dir = repo.path();
    symlink("secret", dir.join("link")).unwrap();
    fs::write(
        dir.join(".gitattributes"),
        "*.rs filter=project diff=project\n",
    )
    .unwrap();
    fs::write(dir.join("src/old.rs"), "changed\n").unwrap();
    fs::write(dir.join("src/λ file#1"), b"\0ABC").unwrap();
    fs::write(
        dir.join("lfs"),
        b"version https://git-lfs.github.com/spec/v1\noid sha256:not-fetched\n",
    )
    .unwrap();
    commit(dir, "special");
    git(
        dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{root},module"),
        ],
    );
    git(dir, &["commit", "-qm", "gitlink"]);
    let marker = dir.join("unexpected-command");
    let command = format!("touch {}", marker.display());
    for key in [
        "filter.project.smudge",
        "diff.project.textconv",
        "diff.project.command",
        "diff.external",
        "core.fsmonitor",
    ] {
        git(dir, &["config", key, &command]);
    }
    config.complete = true;
    config.archive = true;
    let snapshot = capture(dir, &config).unwrap();
    assert!(matches!(snapshot.files["link"].content, Content::Symlink));
    assert!(matches!(
        snapshot.files["src/λ file#1"].content,
        Content::Binary(_)
    ));
    assert!(matches!(snapshot.files["lfs"].content, Content::Lfs));
    assert!(matches!(
        snapshot.files["module"].content,
        Content::Submodule
    ));
    assert!(!marker.exists());
    assert!(!String::from_utf8_lossy(&snapshot.archive.unwrap()).contains("sensitive bytes"));
}

#[test]
fn blob_and_archive_boundaries() {
    let (repo, mut config, _) = project();
    let dir = repo.path();
    fs::write(dir.join("exact"), vec![b'x'; 4 * super::MIB]).unwrap();
    fs::write(dir.join("large"), vec![b'x'; 4 * super::MIB + 1]).unwrap();
    commit(dir, "sizes");
    let snapshot = capture(dir, &config).unwrap();
    assert!(matches!(snapshot.files["exact"].content, Content::Text(_)));
    assert!(matches!(snapshot.files["large"].content, Content::Large));
    config.archive = true;
    assert!(capture(dir, &config).is_err());
    config.exclude.push("large".into());
    assert!(capture(dir, &config).is_ok());
}

#[test]
fn non_ancestor_cannot_be_pinned() {
    let (repo, mut config, _) = project();
    let dir = repo.path();
    git(dir, &["switch", "-qc", "experiment"]);
    fs::write(dir.join("src/old.rs"), "unpublished").unwrap();
    let private = commit(dir, "unpublished");
    config.pins.push(Pin {
        commit: private,
        path: "src/old.rs".into(),
    });
    assert!(capture(dir, &config).is_err());
}

#[test]
fn refs_are_exact_and_tag_targets_are_captured() {
    let (repo, mut config, root) = project();
    let dir = repo.path();
    git(dir, &["tag", "refs/heads/ghost"]);
    config.revision = "refs/heads/ghost".into();
    assert!(capture(dir, &config).is_err());
    git(dir, &["tag", "-am", "version", "v1"]);
    git(dir, &["tag", "-am", "nested", "release", "v1"]);
    config.revision = "refs/tags/release".into();
    config.tags = true;
    let snapshot = capture(dir, &config).unwrap();
    assert_eq!(snapshot.commit, root);
    assert_eq!(snapshot.tags.len(), 3);
    assert!(snapshot.tags.iter().all(|tag| tag.commit == root));
}

#[test]
fn ambient_diff_preferences_do_not_reshape_patches() {
    let (repo, mut config, _) = project();
    let dir = repo.path();
    config.complete = true;
    let first = capture(dir, &config).unwrap();
    for (name, value) in [
        ("diff.noprefix", "true"),
        ("diff.context", "0"),
        ("diff.algorithm", "patience"),
        ("color.ui", "always"),
        ("core.abbrev", "7"),
    ] {
        git(dir, &["config", name, value]);
    }
    let second = capture(dir, &config).unwrap();
    assert_eq!(first.history[0].diff, second.history[0].diff);
}
