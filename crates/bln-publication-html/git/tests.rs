use super::*;
use berlin_git::{Config, Tag};

fn blob(content: Content) -> File {
    File {
        oid: "c".repeat(40),
        size: 12,
        mode: "100644".into(),
        content,
    }
}

fn text(body: &str) -> File {
    blob(Content::Text(body.into()))
}

fn project() -> Snapshot {
    let commit = "a".repeat(40);
    let code = "fn main() {\n    let x = \"<hello>\";\n}";
    let guide = "# The guide\n[Here](#the-guide) [Up](../) [Code](../src/lib.rs#L2)";
    let diff =
        "diff --git a/x b/x\n@@ -1 +1 @@\n-<old>\n+<new>\ndiff --git a/y b/y\nBinary files differ";
    Snapshot {
        config: Config {
            id: "test".into(),
            prefix: "projects/demo".into(),
            clone_url: Some("https://example.test/test.git".into()),
            ..Default::default()
        },
        history: vec![Commit {
            oid: commit.clone(),
            parents: vec!["b".repeat(40), "d".repeat(40)],
            date: "2026-01-01".into(),
            author: Some("A & B".into()),
            message: Some("Update <file>\n\nnotes".into()),
            diff: diff.into(),
        }],
        tags: vec![Tag {
            name: "v1".into(),
            commit: commit.clone(),
        }],
        commit,
        tree: "e".repeat(40),
        files: BTreeMap::from([
            ("src/lib.rs".into(), text(code)),
            ("docs/guide.md".into(), text(guide)),
            ("src/a & b".into(), text("hello")),
            ("CHANGELOG.md".into(), text("Changes")),
        ]),
        pinned: BTreeMap::new(),
        truncated: true,
        archive: Some(vec![]),
    }
}

fn mount() -> Url {
    Url::parse("https://site.test/notebook/").unwrap()
}
fn page(project: &Snapshot, page: &Page) -> String {
    render(project, page, &mount(), &[]).unwrap()
}

fn cite() -> Backlink {
    Backlink {
        path: "src/lib.rs".into(),
        title: "How & why".into(),
        url: "https://site.test/notebook/article.html#ref-1".into(),
        first: 1,
        last: 2,
    }
}

#[test]
fn nested_files_and_source_views_reuse_encoded_routes() {
    let mut repo = project();
    let home = page(&repo, &Page::Home);
    assert!(home.contains("git clone https://example.test/test.git"));
    assert!(home.contains("Download snapshot"));
    assert_eq!(home.matches(">src/</a>").count(), 1);
    assert!(home.contains("projects/demo/files/src/index.html"));
    let dir = page(&repo, &Page::Tree("src".into()));
    assert!(dir.contains("a &amp; b"));
    assert!(dir.contains("a_20_26_20b.html"));
    let file = Page::File {
        commit: repo.commit.clone(),
        path: "src/lib.rs".into(),
    };
    let source = render(&repo, &file, &mount(), &[cite(), cite()]).unwrap();
    assert!(source.contains(mount().join(&route(&repo, &file)).unwrap().as_str()));
    assert!(source.contains("article.html#ref-1"));
    assert!(source.contains("How &amp; why"));
    assert_eq!(source.matches("id=\"L1-L2\"").count(), 1);
    assert!(source.contains("--lines:2"));
    assert!(source.contains("id=\"L3\""));
    assert!(source.contains("style=\"color:"));
    assert!(source.contains("&lt;hello&gt;"));
    let previous = "b".repeat(40);
    repo.pinned
        .insert((previous.clone(), "old".into()), text("stale\n"));
    let old = page(
        &repo,
        &Page::File {
            commit: previous,
            path: "old".into(),
        },
    );
    assert!(old.contains("Historical file") && old.contains("stale"));
    assert!(!old.contains("class=\"repo-path\""));
}

#[test]
fn markdown_links_images_and_html_remain_confined() {
    let mut repo = project();
    repo.files.insert(
        "README.md".into(),
        text(
            r#"# Example

[Guide](docs/guide.md#the-guide) [Files](src/) [Space](src/a%20%26%20b)
[Live](https://site.test/search.html) [Example](http://localhost:8081/test)
[External](https://example.test/docs?x=1&y=2) [Outside](../../../file)
[Unsafe](javascript:alert) [Missing](#unknown) [File](file:///tmp/x)

<script>alert(1)</script>

![Logo](logo.svg) ![Hidden](https://example.test/hidden.png)

```mermaid
graph LR
A --> B
```
"#,
        ),
    );
    let logo = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg">
  <g fill="#123456"><path d="M1 2"/></g>
</svg>"##;
    repo.files.insert("logo.svg".into(), text(logo));
    let home = page(&repo, &Page::Home);
    for expected in [
        "projects/demo/docs/docs/guide.md.html#doc-the-guide",
        "projects/demo/files/src/index.html",
        "a_20_26_20b.html",
        "href=\"https://site.test/search.html\"",
        "<code>http://localhost:8081/test",
        "docs?x=1&amp;y=2",
        "data:image/svg+xml;base64,",
        "alt=\"Logo\"",
        "language-mermaid",
        "View Markdown source",
    ] {
        assert!(home.contains(expected), "missing {expected} in {home}");
    }
    for blocked in [
        "href=\"http://localhost",
        "javascript:",
        "file://",
        "../../../file",
        "#unknown",
        "<script",
        "hidden.png",
    ] {
        assert!(!home.contains(blocked), "{blocked} leaked in {home}");
    }
    let doc = page(&repo, &Page::Doc("docs/guide.md".into()));
    assert!(doc.contains("id=\"doc-the-guide\""));
    assert!(doc.contains("projects/demo/files/index.html"));
    assert!(doc.contains("lib.rs.html#L2"));
    let source = page(
        &repo,
        &Page::File {
            commit: repo.commit.clone(),
            path: "docs/guide.md".into(),
        },
    );
    assert!(source.contains("Read document"));
}

#[test]
fn image_formats_are_allowlisted() {
    for source in [
        r#"<svg><script/></svg>"#,
        r#"<svg onload='x'/>"#,
        r#"<svg><path fill='url(http://example.test)'/></svg>"#,
        r#"<svg><image href='x'/></svg>"#,
        "<!DOCTYPE svg><svg/>",
    ] {
        assert!(media::image(&text(source)).is_none());
    }
    for header in [
        &b"GIF89a"[..],
        &b"\x89PNG\r\n\x1a\n"[..],
        &b"\xff\xd8\xff"[..],
        &b"RIFF....WEBP"[..],
    ] {
        assert!(media::image(&blob(Content::Binary(header.to_vec()))).is_some());
    }
}

#[test]
fn history_and_tags_only_link_to_available_commits() {
    let mut repo = project();
    let history = page(&repo, &Page::History);
    assert!(history.contains("last 1 commit"));
    assert!(history.contains("Update &lt;file&gt;"));
    assert!(history.contains("A &amp; B"));
    let commit = render(
        &repo,
        &Page::Commit(repo.commit.clone()),
        &mount(),
        &[cite()],
    )
    .unwrap();
    assert_eq!(commit.matches("class=\"repo-change\"").count(), 2);
    assert!(commit.contains("article.html#ref-1"));
    assert!(commit.contains("/src/lib.rs.html#L1-L2"));
    assert!(commit.contains("+&lt;new&gt;"));
    assert!(commit.contains("first parent"));
    assert!(!commit.contains("commit/bbbbbbb"));
    let releases = page(&repo, &Page::Releases);
    assert!(releases.contains("v1"));
    assert!(releases.contains("CHANGELOG.md"));
    repo.history[0].diff.clear();
    assert!(page(&repo, &Page::Commit(repo.commit.clone())).contains("No changes"));
    repo.history.clear();
    repo.tags.clear();
    assert!(page(&repo, &Page::History).contains("No commits"));
    assert!(page(&repo, &Page::Releases).contains("No tags"));
    assert!(page(&repo, &Page::Style).contains(".repo-doc"));
}

#[test]
fn file_status_is_visible_and_minified_sources_stay_escaped() {
    let mut repo = project();
    let file = Page::File {
        commit: repo.commit.clone(),
        path: "path".into(),
    };
    for (content, expected) in [
        (Content::Binary(vec![0]), "Binary"),
        (Content::Symlink, "Symbolic link"),
        (Content::Lfs, "Git LFS"),
        (Content::Submodule, "Submodule"),
        (Content::Large, "Large file"),
        (Content::Text("<>".repeat(3000)), "&lt;&gt;"),
    ] {
        repo.files.insert("path".into(), blob(content));
        assert!(page(&repo, &file).contains(expected));
    }
}

#[test]
fn bounded_page_refuses_one_byte_over_without_mutating_previous_content() {
    let mut body = Body::default();
    let limit = PublicationLimits::default().output_bytes;
    body.write_str(&"x".repeat(limit)).unwrap();
    assert!(body.write_str("x").is_err());
    assert_eq!(body.0.len(), limit);
}
