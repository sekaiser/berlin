//! Repository Markdown uses Comrak in safe mode. The notebook's trusted raw
//! HTML and shortcode expansion are deliberately unavailable to Git sources.
use super::*;
use comrak::html::{self, ChildRendering, Context};
use comrak::nodes::{Node, NodeValue};
use comrak::{Anchorizer, Arena, Options, parse_document};
use percent_encoding::percent_decode_str;

impl Browser<'_> {
    pub(super) fn document(&self, out: &mut Body, path: &str) -> fmt::Result {
        let file = self.repo.files.get(path).ok_or(fmt::Error)?;
        let Content::Text(text) = &file.content else {
            return Err(fmt::Error);
        };
        if !path.eq_ignore_ascii_case("README.md") {
            self.breadcrumbs(out, path)?;
        }
        let mut options = Options::default();
        options.extension.table = true;
        options.extension.strikethrough = true;
        options.extension.tasklist = true;
        options.extension.header_id_prefix = Some("doc-".into());
        options.extension.header_id_prefix_in_href = true;
        options.render.escape = true;

        let arena = Arena::new();
        let root = parse_document(&arena, text, &options);
        let mut ids = Anchorizer::new();
        let headings = root
            .descendants()
            .filter(|n| matches!(n.data().value, NodeValue::Heading(_)))
            .map(|n| ids.anchorize(&n.collect_text()))
            .collect();
        let doc = Document {
            browser: self,
            path,
            headings,
        };
        out.write_str(r#"<article class="repo-doc study-prose">"#)?;
        html::format_document_with_formatter(
            root,
            &options,
            out,
            &Default::default(),
            format_node,
            &doc,
        )?;
        write!(
            out,
            "</article><p>{}</p>",
            self.link(&self.file(path), "View Markdown source")
        )
    }
}

struct Document<'a> {
    browser: &'a Browser<'a>,
    path: &'a str,
    headings: BTreeSet<String>,
}

impl Document<'_> {
    fn resolve(&self, raw: &str) -> Option<String> {
        if let Ok(url) = Url::parse(raw) {
            berlin_publication::validate_public_url(&url).ok()?;
            return (!preview(&url)).then(|| url.into());
        }
        let (target, fragment) = raw.split_once('#').unwrap_or((raw, ""));
        let path = resolve_path(self.path, target)?;
        let page = self.browser.destination(&path)?;
        let mut url = self.browser.href(&page);
        if !fragment.is_empty() {
            let id = percent_decode_str(fragment).decode_utf8().ok()?;
            url += &self.fragment(&page, &id)?;
        }
        Some(url)
    }

    fn fragment(&self, page: &Page, id: &str) -> Option<String> {
        match page {
            // Production validation checks cross-document targets. A fixture
            // may contain authored anchors for another renderer in raw HTML.
            Page::Doc(path) if path != self.path || self.headings.contains(id) => {
                Some(format!("#doc-{id}"))
            }
            Page::File { path, .. } => {
                let line = id.strip_prefix('L')?.parse::<usize>().ok()?;
                let Content::Text(text) = &self.browser.repo.files.get(path)?.content else {
                    return None;
                };
                (line > 0 && text.lines().nth(line - 1).is_some()).then(|| format!("#L{line}"))
            }
            _ => None,
        }
    }

    fn image(&self, url: &str) -> Option<String> {
        let file = resolve_path(self.path, url)?;
        media::image(self.browser.repo.files.get(&file)?)
    }
}

fn format_node(
    ctx: &mut Context<&Document<'_>>,
    node: Node<'_>,
    entering: bool,
) -> std::result::Result<ChildRendering, fmt::Error> {
    match &node.data().value {
        NodeValue::Link(link) => {
            render_link(ctx, &link.url, entering)?;
            Ok(ChildRendering::HTML)
        }
        NodeValue::Image(image) => {
            if entering {
                render_image(ctx, node, &image.url)?;
            }
            Ok(ChildRendering::Skip)
        }
        _ => html::format_node_default(ctx, node, entering),
    }
}

fn render_link(ctx: &mut Context<&Document<'_>>, url: &str, entering: bool) -> fmt::Result {
    if let Some(href) = ctx.user.resolve(url) {
        if entering {
            write!(ctx, r#"<a href="{}">"#, escape(&href))?;
        } else {
            ctx.write_str("</a>")?;
        }
    } else if !entering && Url::parse(url).is_ok_and(|url| preview(&url)) {
        write!(ctx, " (<code>{}</code>)", escape(url))?;
    }
    Ok(())
}

fn render_image(ctx: &mut Context<&Document<'_>>, node: Node<'_>, url: &str) -> fmt::Result {
    let label = node.collect_text();
    if let Some(uri) = ctx.user.image(url) {
        write!(ctx, r#"<img src="{uri}" alt="{}">"#, escape(&label))?;
    } else {
        ctx.escape(&label)?;
    }
    Ok(())
}

fn preview(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    matches!(host, "localhost" | "[::1]" | "[::]")
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host.starts_with("0.")
        || url.path().contains("/__berlin/")
}

// Split URL delimiters before decoding. Resolve exclusively in the selected
// tree. Paths may point at a directory, but never above its repository root.
fn resolve_path(source: &str, target: &str) -> Option<String> {
    if target.starts_with("//") {
        return None;
    }
    let raw = target.split('?').next()?;
    if raw.is_empty() {
        return Some(source.into());
    }
    let path = percent_decode_str(raw).decode_utf8().ok()?;
    normalize(source, &path)
}

fn normalize(source: &str, path: &str) -> Option<String> {
    let mut parts = Vec::new();
    if !path.starts_with('/') {
        parts.extend(source.split('/'));
        parts.pop();
    }
    for part in path.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}
