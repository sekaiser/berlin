//! Repository projections share site routing and the theme's owned page slot.
//! The snapshot is the only input. Never resolve a filename against the host.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write};

use berlin_document_html::LineHighlighter;
use berlin_git::{Commit, Content, File, Snapshot};
use berlin_publication::git::{Page, is_doc, route};
use berlin_publication::{Code, Diagnostic, PublicationLimits, Result, Stage};
use html_escape::encode_double_quoted_attribute as escape;
use url::Url;

mod history;
mod markdown;
mod media;

#[cfg(test)]
mod tests;

pub(crate) struct Backlink {
    pub path: String,
    pub title: String,
    pub url: String,
    pub first: usize,
    pub last: usize,
}

struct Browser<'a> {
    repo: &'a Snapshot,
    root: String,
    mount: &'a Url,
    backlinks: &'a [Backlink],
}

// Stop before a small blob with many lines or repeated image references can
// amplify into an unbounded page. Site-wide accounting happens at installation.
#[derive(Default)]
struct Body(String);

impl Write for Body {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if self.0.len().saturating_add(value.len()) > PublicationLimits::default().output_bytes {
            return Err(fmt::Error);
        }
        self.0.push_str(value);
        Ok(())
    }
}

pub(crate) fn render(
    repo: &Snapshot,
    page: &Page,
    mount: &Url,
    backlinks: &[Backlink],
) -> Result<String> {
    if matches!(page, Page::Style) {
        return Ok(include_str!("git/repository.css").into());
    }
    let path = route(repo, page);
    let browser = Browser {
        repo,
        root: "../".repeat(path.matches('/').count()),
        mount,
        backlinks,
    };
    let mut out = Body::default();
    browser.write_page(&mut out, page).map_err(|_| {
        Diagnostic::new(
            Code::ResourceLimit,
            Stage::Presentation,
            format!("cannot render repository page within output limits: {path}"),
        )
    })?;
    Ok(out.0)
}

impl Browser<'_> {
    fn href(&self, page: &Page) -> String {
        format!("{}{}", self.root, route(self.repo, page))
    }

    fn link(&self, page: &Page, text: &str) -> String {
        format!(r#"<a href="{}">{}</a>"#, self.href(page), escape(text))
    }

    fn file(&self, path: &str) -> Page {
        Page::File {
            commit: self.repo.commit.clone(),
            path: path.into(),
        }
    }

    fn destination(&self, path: &str) -> Option<Page> {
        if let Some(file) = self.repo.files.get(path) {
            return Some(if is_doc(path, file) {
                Page::Doc(path.into())
            } else {
                self.file(path)
            });
        }
        let prefix = format!("{path}/");
        let directory = path.is_empty()
            || self
                .repo
                .files
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&prefix));
        directory.then(|| Page::Tree(path.into()))
    }

    fn write_page(&self, out: &mut Body, page: &Page) -> fmt::Result {
        out.write_str(r#"<div class="repository">"#)?;
        self.navigation(out, page)?;
        self.content(out, page)?;
        out.write_str("</div>")
    }

    fn content(&self, out: &mut Body, page: &Page) -> fmt::Result {
        match page {
            Page::Home => self.home(out),
            Page::Tree(path) => self.tree(out, path),
            Page::Doc(path) => self.document(out, path),
            Page::File { commit, path } => self.source(out, commit, path),
            Page::Commit(oid) => self.commit(out, oid),
            Page::History => self.history(out),
            Page::Releases => self.releases(out),
            Page::Style | Page::Archive => Err(fmt::Error),
        }
    }

    fn navigation(&self, out: &mut Body, page: &Page) -> fmt::Result {
        let project = &self.repo.config.id;
        let oid = match page {
            Page::File { commit, .. } | Page::Commit(commit) => commit,
            _ => &self.repo.commit,
        };
        write!(
            out,
            r#"<nav aria-label="Repository" class="repo-nav"><strong>{}</strong>"#,
            self.link(&Page::Home, project)
        )?;
        for (page, label) in [
            (Page::Tree(String::new()), "Files"),
            (Page::History, "History"),
            (Page::Releases, "Releases"),
        ] {
            out.write_str(&self.link(&page, label))?;
        }
        write!(out, "<code>{}</code></nav>", self.commit_link(oid))
    }

    fn home(&self, out: &mut Body) -> fmt::Result {
        out.write_str(r#"<div class="repo-actions">"#)?;
        if let Some(url) = &self.repo.config.clone_url {
            write!(out, "<code>git clone {}</code>", escape(url))?;
        }
        if self.repo.archive.is_some() {
            out.write_str(&self.link(&Page::Archive, "Download snapshot"))?;
        }
        out.write_str("</div>")?;
        if let Some((path, _)) = self
            .repo
            .files
            .iter()
            .find(|(path, file)| path.eq_ignore_ascii_case("README.md") && is_doc(path, file))
        {
            self.document(out, path)
        } else {
            self.tree(out, "")
        }
    }

    fn breadcrumbs(&self, out: &mut Body, path: &str) -> fmt::Result {
        write!(
            out,
            r#"<nav class="repo-path" aria-label="Path">{}"#,
            self.link(&Page::Tree(String::new()), "Files")
        )?;
        for (end, _) in path.match_indices('/') {
            let prefix = &path[..end];
            write!(
                out,
                " / {}",
                self.link(&Page::Tree(prefix.into()), basename(prefix))
            )?;
        }
        write!(out, " / {}</nav>", escape(basename(path)))
    }

    fn tree(&self, out: &mut Body, path: &str) -> fmt::Result {
        if !path.is_empty() {
            self.breadcrumbs(out, path)?;
        }
        write!(
            out,
            "<h1>{}</h1>",
            escape(if path.is_empty() {
                "Files"
            } else {
                basename(path)
            })
        )?;
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        self.tree_entries(out, &prefix)
    }

    fn tree_entries(&self, out: &mut Body, prefix: &str) -> fmt::Result {
        // BTreeMap guarantees adjacent children. Emit each subdirectory once.
        let mut children = BTreeMap::new();
        for (key, file) in self.repo.files.range(prefix.to_owned()..) {
            let Some(name) = key.strip_prefix(prefix) else {
                break;
            };
            if let Some((dir, _)) = name.split_once('/') {
                children.insert((false, dir), None);
            } else {
                children.insert((true, name), Some(file));
            }
        }
        out.write_str(r#"<ul class="repo-entries">"#)?;
        for ((_, name), file) in children {
            let path = format!("{prefix}{name}");
            let (page, label, detail) = match file {
                Some(file) => (
                    self.destination(&path).ok_or(fmt::Error)?,
                    name.to_owned(),
                    format!("{} · {} B", kind(file), file.size),
                ),
                None => (Page::Tree(path), format!("{name}/"), "Directory".to_owned()),
            };
            write!(
                out,
                "<li>{}<small>{detail}</small></li>",
                self.link(&page, &label)
            )?;
        }
        out.write_str("</ul>")
    }

    fn source(&self, out: &mut Body, commit: &str, path: &str) -> fmt::Result {
        let file = self.source_header(out, commit, path)?;
        self.references(out, None)?;
        match &file.content {
            Content::Text(text) => self.code(out, path, text),
            _ => write!(
                out,
                "<p>{} · <code>{}</code></p>",
                kind(file),
                escape(&file.oid)
            ),
        }
    }

    fn source_file(
        &self,
        out: &mut Body,
        commit: &str,
        path: &str,
    ) -> std::result::Result<&File, fmt::Error> {
        if commit == self.repo.commit {
            self.breadcrumbs(out, path)?;
            self.repo.files.get(path)
        } else {
            write!(out, "<p>Historical file · {}</p>", escape(path))?;
            self.repo.pinned.get(&(commit.into(), path.into()))
        }
        .ok_or(fmt::Error)
    }

    fn source_header(
        &self,
        out: &mut Body,
        commit: &str,
        path: &str,
    ) -> std::result::Result<&File, fmt::Error> {
        let file = self.source_file(out, commit, path)?;
        write!(out, "<h1>{}</h1>", escape(basename(path)))?;
        let file_page = Page::File {
            commit: commit.into(),
            path: path.into(),
        };
        let url = self
            .mount
            .join(&route(self.repo, &file_page))
            .map_err(|_| fmt::Error)?;
        write!(
            out,
            r#"<div class="repo-actions"><span>{} · {} B</span><a href="{}">Link to this revision</a>"#,
            kind(file),
            file.size,
            escape(url.as_str())
        )?;
        if commit == self.repo.commit && is_doc(path, file) {
            out.write_str(&self.link(&Page::Doc(path.into()), "Read document"))?;
        }
        out.write_str("</div>")?;
        Ok(file)
    }

    fn references(&self, out: &mut Body, commit: Option<&str>) -> fmt::Result {
        if self.backlinks.is_empty() {
            return Ok(());
        }
        out.write_str(r#"<aside class="repo-citations"><strong>Referenced in</strong><ol>"#)?;
        for link in self.backlinks {
            write!(
                out,
                r#"<li><a href="{}">{}</a> · "#,
                escape(&link.url),
                escape(&link.title)
            )?;
            let (first, last) = (link.first, link.last);
            if let Some(commit) = commit {
                let route = berlin_publication::git::file_route(self.repo, commit, &link.path);
                write!(
                    out,
                    r#"<a href="{}{route}#L{first}-L{last}"><code>{}:{first}–{last}</code></a>"#,
                    self.root,
                    escape(&link.path)
                )?;
            } else {
                write!(
                    out,
                    r##"<a href="#L{first}-L{last}">lines {first}–{last}</a>"##
                )?;
            }
            out.write_str("</li>")?;
        }
        out.write_str("</ol></aside>")
    }

    fn code(&self, out: &mut Body, path: &str, text: &str) -> fmt::Result {
        let ranges = self
            .backlinks
            .iter()
            .map(|b| (b.first, b.last))
            .collect::<BTreeSet<_>>();
        let mut ranges = ranges.into_iter().peekable();
        out.write_str(r#"<pre class="repo-code" tabindex="0" aria-label="Source code"><code>"#)?;
        let mut line = |n: usize, html: &str| {
            write!(out, r#"<span id="L{n}">"#)?;
            while let Some((_, end)) = ranges.next_if(|(first, _)| *first == n) {
                let count = end - n + 1;
                write!(
                    out,
                    r#"<span id="L{n}-L{end}" class="repo-range" style="--lines:{count}"></span>"#
                )?;
            }
            write!(out, r##"<a href="#L{n}">{n}</a>{html}</span>"##)
        };
        highlight(path, text, &mut line)?;
        out.write_str("</code></pre>")
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn kind(file: &File) -> &'static str {
    match file.content {
        Content::Text(_) => "Text",
        Content::Binary(_) => "Binary",
        Content::Large => "Large file · preview omitted",
        Content::Symlink => "Symbolic link · not followed",
        Content::Submodule => "Submodule · not loaded",
        Content::Lfs => "Git LFS pointer",
    }
}

fn highlight(
    path: &str,
    text: &str,
    line: &mut impl FnMut(usize, &str) -> fmt::Result,
) -> fmt::Result {
    thread_local! { static HIGHLIGHTER: LineHighlighter = LineHighlighter::default(); }
    let lang = basename(path).rsplit('.').next();
    // Bound the work on minified lines; their entire source remains available.
    if text.lines().any(|line| line.len() > 4096) {
        return text
            .split_inclusive('\n')
            .enumerate()
            .try_for_each(|(i, raw)| line(i + 1, &escape(raw)));
    }
    HIGHLIGHTER.with(|syntax| {
        syntax
            .iter_lines(lang, text)
            .enumerate()
            .try_for_each(|(i, html)| line(i + 1, &html))
    })
}
