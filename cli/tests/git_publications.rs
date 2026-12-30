//! Exercise the real CLI and production bundle without the developer's repository.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn invoke(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bln"))
        .env("BERLIN_DIR", root)
        .env(
            "BERLIN_THEME_DIR",
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("themes"),
        )
        .args(args)
        .output()
        .unwrap()
}

fn run(root: &Path, args: &[&str]) -> String {
    let result = invoke(root, args);
    assert!(
        result.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().into()
}

fn git(path: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(path)
        // A pre-commit hook inherits the author of the real commit.
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2025-01-02T03:04:05Z")
        .env("GIT_COMMITTER_DATE", "2025-01-02T03:04:05Z")
        .args([
            "-c",
            "user.name=Writer",
            "-c",
            "user.email=writer@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

fn commit(repo: &Path) -> String {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "Record the example"]);
    git(repo, &["rev-parse", "HEAD"])
}

fn project() -> (tempfile::TempDir, PathBuf, String) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("project");
    fs::create_dir(&dir).unwrap();
    let repo = temp.path().join("example");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(
        repo.join("hello.rs"),
        "fn main() {\n    println!(\"visible\");\n}\n",
    )
    .unwrap();
    fs::write(repo.join("private"), "NEVER_IN_OUTPUT").unwrap();
    fs::write(
        repo.join("README.md"),
        "# Example\n\n[code](hello.rs#L1)\n\n<script>bad()</script>\n",
    )
    .unwrap();
    let oid = commit(&repo);
    (temp, dir, oid)
}

fn configure(dir: &Path, source: &str) {
    fs::write(
        dir.join("berlin.pipeline.rhai"),
        format!(
            r#"
const SOURCE_ROOTS = #{{fixtures:".."}};
{source}
pipeline site {{
    output render_html(compose(content,layout),"_site",html_config(#{{
        url:"https://example.github.io/project/",theme:"@notebook",author:"Writer", title:"Projects"
    }})).deploy_to(github_pages("example/project"));
}}
"#
        ),
    )
    .unwrap();
}
fn read(root: &Path, file: &str) -> String {
    fs::read_to_string(root.join(file)).unwrap()
}

#[test]
fn repository_only_site_seals_current_objects_and_preserves_earlier_releases() {
    let (temp, dir, oid) = project();
    let repo = temp.path().join("example");
    let script = r#"let content=catalog([load_git("@fixtures/example",#{
        id:"test", revision:"refs/heads/main", history:3, archive:true,
        messages:true, authors:true, tags:true, exclude:["private"]
    })]);
    let layout=repository_site("test");"#;
    configure(&dir, script);
    fs::write(repo.join("hello.rs"), "UNCOMMITTED").unwrap();
    run(&dir, &["plan", "--pipeline", "site"]);
    let report: Value =
        serde_json::from_str(&run(&dir, &["check", "--pipeline", "site", "--json"])).unwrap();
    assert_eq!(report["report"]["sources"], 1);
    run(&dir, &["build", "--pipeline", "site", "--dry-run"]);
    assert!(!dir.join("_site").exists());
    assert!(!dir.join(".berlin").exists());
    let release = || run(&dir, &["release", "--pipeline", "site", "--production"]);
    let first = release();
    let sealed = dir.join(".berlin/releases").join(&first).join("site");
    let home = read(&sealed, "index.html");
    assert!(home.contains("Download snapshot") && !home.contains("<script>bad()"));
    let file = read(&sealed, &format!("src/{oid}/hello.rs.html"));
    assert!(file.contains("visible") && !file.contains("UNCOMMITTED"));
    assert!(sealed.join(format!("snapshot-{oid}.tar")).is_file());
    assert!(!read(&sealed, "publication.json").contains(temp.path().to_str().unwrap()));
    for path in [
        "search/index.json",
        "publication.json",
        &format!("commit/{oid}.html"),
    ] {
        assert!(!read(&sealed, path).contains("NEVER_IN_OUTPUT"));
    }
    assert_eq!(release(), first);
    git(&repo, &["tag", "-a", "v1", "-m", "Tag"]);
    let second = release();
    assert_ne!(second, first);
    let next = dir.join(".berlin/releases").join(&second).join("site");
    assert!(read(&next, "releases/index.html").contains("v1"));
    assert!(!read(&sealed, "releases/index.html").contains(">v1<"));
    run(&dir, &["release-diff", &first, &second, "--json"]);
    run(&dir, &["release-plan", &first]);
    fs::write(sealed.join("index.html"), "tampered").unwrap();
    assert!(!invoke(&dir, &["release-plan", &first]).status.success());
}

#[test]
fn citations_follow_pinned_source_after_a_rename_and_errors_roll_back() {
    let (temp, dir, oid) = project();
    let repo = temp.path().join("example");
    let pipeline=r#"
    let one=load_git("@fixtures/example",#{
        id:"one", revision:"refs/heads/main", prefix:"projects/one", history:3,
        exclude:["private"], pins:[#{commit:"OID",path:"hello.rs"}]
    }).named("first");
    let two=load_git("@fixtures/example",#{
        id:"two", revision:"OID", prefix:"projects/two", include:["hello.rs"]
    }).named("second");
    let content=catalog([one,two,documents(load_markdown("*.md")),resources(load_data("external.yaml"))],
        publication_options(#{source_site_url:"https://example.github.io/project/"}));
    let layout=notebook(#{repositories:["one","two"]});"#.replace("OID",&oid);
    configure(&dir, &pipeline);
    fs::write(dir.join("external.yaml"),"schema_version: 1\nresources:\n  - {id: remote, kind: repository, title: Remote, url: 'https://example.org/source'}\n").unwrap();
    fs::write(dir.join("draft.md"),"---\nid: draft\nkind: note\ntitle: SecretDraft\ndraft: true\n---\n\n[omit](git:absent@bad:file#L1)\n").unwrap();
    let note = format!(
        "---\nid: example\nslug: example\nkind: note\ntitle: Example article\npublished: 2026-01-01\n---\n\n[First](git:one@{oid}:hello.rs#L1-L2)\n\n[Second](git-embed:one@{oid}:hello.rs#L1-L2)\n"
    );
    fs::write(dir.join("note.md"), &note).unwrap();
    let build = ["build", "--production", "--pipeline", "site", "--no-cache"];
    run(&dir, &build);
    let site = dir.join("_site");
    let path = format!("projects/one/src/{oid}/hello.rs.html");
    let article = read(&site, "notes/example.html");
    assert!(article.contains("visible") && article.contains(&format!("{path}#L1-L2")));
    assert!(!article.contains("git-embed:"));
    let receipts = read(&dir, ".berlin/receipts/site.json");
    assert!(receipts.contains("git:one") && receipts.contains("git:two"));
    let release = || run(&dir, &["release", "--pipeline", "site", "--production"]);
    let before = release();
    git(&repo, &["mv", "hello.rs", "new.rs"]);
    let tip = commit(&repo);
    run(&dir, &build);
    assert_eq!(read(&site, "notes/example.html"), article);
    assert!(
        site.join(format!("projects/one/src/{tip}/new.rs.html"))
            .is_file()
    );
    assert!(
        site.join(format!("projects/two/src/{oid}/hello.rs.html"))
            .is_file()
    );
    let after = release();
    assert_ne!(before, after);
    let diff = run(&dir, &["release-diff", &before, &after, "--json"]);
    assert!(diff.contains("new.rs.html"));
    run(&dir, &["release-plan", &before]);
    let source = read(&site, &path);
    assert!(
        source.contains("L1-L2")
            && source.contains("example.html#bln-git-1")
            && source.contains("example.html#bln-git-2")
    );
    assert!(!source.contains("SecretDraft"));
    let manifest = read(&site, "publication.json");
    let parsed: Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(parsed["repositories"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["citations"][0]["commit"], oid);
    assert_eq!(parsed["citations"][0]["path"], "hello.rs");
    assert!(read(&site, "search/index.json").contains("new.rs"));
    for invalid in [
        note.replace("L1-L2", "L1-L999"),
        note.replace("one@", "remote@"),
        note.replace("hello.rs", "private"),
    ] {
        fs::write(dir.join("note.md"), invalid).unwrap();
        let checked = invoke(&dir, &["check", "--pipeline", "site", "--json"]);
        assert!(!checked.status.success());
        assert!(!invoke(&dir, &build).status.success());
        assert_eq!(read(&site, "publication.json"), manifest);
    }
    fs::write(dir.join("note.md"), &note).unwrap();
    // Matching bytes and routes on another mount cannot satisfy a citation.
    let alias = pipeline
        .replace("projects/two", "projects/one")
        .replace(r#"["one","two"]"#, r#"["two"]"#);
    configure(&dir, &alias);
    assert!(!invoke(&dir, &build).status.success());
    configure(&dir, &pipeline.replace("projects/two", "PROJECTS/one"));
    assert!(!invoke(&dir, &build).status.success());
    assert_eq!(read(&site, "publication.json"), manifest);
}

#[test]
fn custom_site_routes_are_checked_before_writes_and_work_at_the_origin_root() {
    let (_temp, dir, oid) = project();
    let script = r#"
    let content = catalog([load_git("@fixtures/example", #{
        id:"test", revision:"refs/heads/main", exclude:["private"]
    })]);
    fn custom(catalog) {
        let pages = site("example", #{title:"Example"});
        pages.add_repository("test");
        pages.add_search(catalog.select(#{origins_any:["git"]}));
        pages
    }
    let layout = Fn("custom");"#;
    configure(&dir, script);
    let config = dir.join("berlin.pipeline.rhai");
    let definition = fs::read_to_string(&config)
        .unwrap()
        .replace("https://example.github.io/project/", "https://example.org/");
    fs::write(&config, &definition).unwrap();
    run(&dir, &["build", "--pipeline", "site", "--production"]);
    let index = read(&dir, "_site/index.html");
    assert!(index.contains("https://example.org/"));
    assert!(read(&dir, "_site/search/index.json").contains(&format!("src/{oid}/hello.rs.html")));
    fs::write(
        &config,
        definition.replace(
            r#"pages.add_repository("test");"#,
            r#"pages.add_repository("test"); pages.add_repository("test");"#,
        ),
    )
    .unwrap();
    assert!(
        !invoke(&dir, &["check", "--pipeline", "site", "--json"])
            .status
            .success()
    );
    assert_eq!(read(&dir, "_site/index.html"), index);
}
