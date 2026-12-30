use super::*;

impl Browser<'_> {
    pub(super) fn commit_link(&self, oid: &str) -> String {
        let short = oid.get(..12).unwrap_or(oid);
        if self.repo.history.iter().any(|entry| entry.oid == oid) {
            self.link(&Page::Commit(oid.into()), short)
        } else {
            escape(short).into_owned()
        }
    }

    pub(super) fn history(&self, out: &mut Body) -> fmt::Result {
        out.write_str("<h1>History</h1>")?;
        if self.repo.history.is_empty() {
            return out.write_str("<p>No commits selected for publication.</p>");
        }
        if self.repo.truncated {
            write!(
                out,
                "<p>First-parent history · last {} {}</p>",
                self.repo.history.len(),
                if self.repo.history.len() == 1 {
                    "commit"
                } else {
                    "commits"
                }
            )?;
        }
        out.write_str(r#"<ol class="repo-log">"#)?;
        for entry in &self.repo.history {
            self.log_entry(out, entry)?;
        }
        out.write_str("</ol>")
    }

    fn log_entry(&self, out: &mut Body, entry: &Commit) -> fmt::Result {
        write!(
            out,
            "<li><div>{}</div><small>",
            self.link(&Page::Commit(entry.oid.clone()), summary(entry))
        )?;
        details(out, entry)?;
        out.write_str("</small></li>")
    }

    pub(super) fn commit(&self, out: &mut Body, oid: &str) -> fmt::Result {
        let entry = self
            .repo
            .history
            .iter()
            .find(|entry| entry.oid == oid)
            .ok_or(fmt::Error)?;
        write!(out, "<h1>{}</h1><p>", escape(summary(entry)))?;
        details(out, entry)?;
        out.write_str("</p>")?;
        self.commit_parents(out, entry)?;
        self.references(out, Some(oid))?;
        diff(out, &entry.diff)
    }

    fn commit_parents(&self, out: &mut Body, entry: &Commit) -> fmt::Result {
        for (i, parent) in entry.parents.iter().enumerate() {
            write!(
                out,
                "<p>Parent {} · <code>{}</code></p>",
                i + 1,
                self.commit_link(parent)
            )?;
        }
        if entry.parents.len() > 1 {
            out.write_str("<p>Changes relative to the first parent.</p>")?;
        }
        Ok(())
    }

    pub(super) fn releases(&self, out: &mut Body) -> fmt::Result {
        out.write_str("<h1>Releases</h1>")?;
        if self.repo.tags.is_empty() {
            out.write_str("<p>No tags selected for publication.</p>")?;
        }
        self.release_notes(out)?;
        out.write_str(r#"<ul class="repo-entries">"#)?;
        for tag in &self.repo.tags {
            write!(
                out,
                "<li>{}<code>{}</code></li>",
                escape(&tag.name),
                self.commit_link(&tag.commit)
            )?;
        }
        out.write_str("</ul>")
    }

    fn release_notes(&self, out: &mut Body) -> fmt::Result {
        for path in ["CHANGELOG.md", "RELEASES.md", "RELEASE_NOTES.md"] {
            if let Some(page) = self.destination(path) {
                write!(out, "<p>{}</p>", self.link(&page, path))?;
            }
        }
        Ok(())
    }
}

fn summary(entry: &Commit) -> &str {
    entry
        .message
        .as_deref()
        .and_then(|s| s.lines().next())
        .filter(|s| !s.is_empty())
        .unwrap_or("Commit")
}

fn details(out: &mut Body, entry: &Commit) -> fmt::Result {
    write!(
        out,
        "<code>{}</code> · {}",
        escape(&entry.oid),
        escape(&entry.date)
    )?;
    if let Some(author) = &entry.author {
        write!(out, " · {}", escape(author))?;
    }
    Ok(())
}

fn diff(out: &mut Body, patch: &str) -> fmt::Result {
    if patch.is_empty() {
        return out.write_str("<p>No changes to the selected files.</p>");
    }
    for file in patch.split("\ndiff --git ") {
        let (header, delta) = file.split_once('\n').unwrap_or((file, ""));
        let header = header.strip_prefix("diff --git ").unwrap_or(header);
        write!(
            out,
            r#"<h2 class="repo-change">{}</h2><pre class="repo-diff" tabindex="0"><code>"#,
            escape(header)
        )?;
        for line in delta.lines() {
            let class = diff_class(line);
            writeln!(out, r#"<span class="{class}">{}</span>"#, escape(line))?;
        }
        out.write_str("</code></pre>")?;
    }
    Ok(())
}

fn diff_class(line: &str) -> &'static str {
    match line.as_bytes().first() {
        Some(b'+') => "added",
        Some(b'-') => "removed",
        Some(b'@') => "hunk",
        _ => "context",
    }
}
