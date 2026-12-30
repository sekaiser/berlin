# Cite source code from an article

A Git citation names the repository ID, full commit ID, repository-relative
path and inclusive lines. The article links to the file at that revision.
A quotation also renders the source directly from the selected blob.

## Select the source

Mount the [Git snapshot](git-snapshots.md) on the same site as the article.
For example, with a Berlin checkout in `source` and your Markdown in `notes`:

```rhai
let content = catalog([
    documents(load_markdown("notes/*.md")),
    load_git("source", #{
        id: "berlin", revision: "refs/heads/main", prefix: "projects/berlin",
        pins: [#{
            commit: "52425a3693b6147bf8f9a10b46e378e136b9f429",
            path: "crates/bln-document-html/code.rs"
        }]
    })
], publication_options(#{source_site_url: "https://example.test/notebook"}));

pipeline site {
    output render_html(
        compose(content, notebook(#{repositories: ["berlin"]})),
        "_site",
        html_config(#{theme: "@notebook", url: "https://example.test/notebook"})
    );
}
```

A file at the selected tip is already available. Add its exact commit and path
to `pins` before advancing a branch, even if the file has not changed. This
keeps the original source page available if the file is later moved or deleted.
A historical pin publishes the **whole file**. Review its contents before
including it. A history entry or an external resource card alone cannot
supply the file.

## Write the article

In Markdown, use `git:` for an inline link and `git-embed:` in a paragraph of
its own for a quotation. Here is the syntax used in
[Berlin's listing-anchor article](../support/berlin-site/content/listing-anchors.md).

```markdown
Read [the anchor function](git:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326).

[Implementation](git-embed:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326)
```

Org uses the same targets.

```org
Read [[git:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326][the anchor function]].

[[git-embed:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326][Implementation]]
```

Use a full lowercase commit ID. For one line, write `#L308`. For a range, use
`#L308-L326`. Percent-encode spaces, literal percent signs and number signs
in filenames as `%20`, `%25` and `%23`. Keep slashes between path segments.
Standard `git://` links still represent external URLs.

## Validate and inspect

For Org, use the bundled exporter or update a project-local copy and run the
Org pipeline first. The exporter carries the original source line in the
generated link title. It never consults Git or runs source blocks. Point
`load_markdown` at the exported Markdown and run
`bln check --pipeline site --json`, followed by `bln build --production --pipeline site`.

A published citation to an unavailable revision, excluded file, non-text
object or invalid range fails the build with the document ID and line.
Unpublished drafts contribute no backlinks. Each placement has its own anchor,
including repeated quotations. Source pages link back to the published
passages. The publication manifest identifies the commit, path, blob, lines
and source anchor. Plain text keeps the label and quoted code.

Each reference counts toward the catalog's occurrence limit. The sum of file
sizes scanned for all citations, including repeated uses, must fit the
fragment byte budget. The serialized citation evidence also has to fit the
property byte budget.
