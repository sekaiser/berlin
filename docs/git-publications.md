# Publish a Git repository

Berlin can turn a committed tree into a static website. Start on its README,
browse directories and documentation, inspect a version of a file and follow
its citations back to articles. The repository pages, articles and search
index share one release. Git is needed on the build machine only. This reading
experience was inspired by [Alex Chan’s static Git browser](https://alexwlchan.net/2026/static-git/).

## Standalone site

Put a self-contained checkout or bare repository at `source` inside a Berlin
project. Save this as `berlin.pipeline.rhai`. Change the branch, URL and owner
to match your project.

```rhai
let tree = load_git("source", #{
    id: "compiler", revision: "refs/heads/main", history: 8,
    tags: true, clone_url: "https://github.com/example/compiler.git"
});

pipeline site {
    output render_html(
        compose(catalog([tree]), repository_site("compiler")),
        "_site",
        html_config(#{
            url: "https://example.github.io/compiler/",
            theme: "@notebook", title: "Compiler", author: "Example"
        })
    ).deploy_to(github_pages("example/compiler"));
}
```

With the [project and theme paths configured](local-publishing.md), run
`bln check --pipeline site --json`, then `bln build --production --pipeline site`.
Use `bln serve --pipeline site --watch` for preview. The graph records a
selection. Only execution reads the repository. Use a full commit ID for
a repeatable build and keep any selected tag refs fixed.

The required settings are `id` and `revision`. The default publishes the
entire selected tree. Review the [selection and limits](git-snapshots.md)
before enabling history, names, subjects, tags or downloads. Excluding a file
cannot remove references to it from other published files or commit messages.
Check the entire selection before sharing it.

## Notebook and custom compositions

For a project with an adjacent `sources/compiler` checkout and authored Markdown,
mount the repository under a path relative to the site's public base. Do not
repeat the site URL's path in `prefix`. Choose distinct IDs, prefixes and graph
node names when loading more than one source.

```rhai
const SOURCE_ROOTS = #{projects: "../sources"};
let compiler = load_git("@projects/compiler", #{
    id: "compiler", revision: "refs/heads/main", prefix: "projects/compiler"
}).named("compiler");
let content = catalog([
    documents(load_markdown("notes/*.md")), compiler
], publication_options(#{source_site_url: "https://example.org/"}));

pipeline site {
    output render_html(
        compose(content, notebook(#{repositories: ["compiler"]})),
        "_site",
        html_config(#{url: "https://example.org/", theme: "@notebook",
                      title: "Notes", author: "Example"})
    );
}
```

In a custom composition, call `site.add_repository("compiler")` on the site
being assembled. Include the Git resource in `site.add_search(selection)` to
index the project, selected paths and documentation. A catalog entry of kind
`repository` from YAML or CSV remains a link to an external project. Only a
`git:compiler` resource with `has_git_tree` supplies files.

[Markdown and Org citations](git-references.md) link or quote a file by
commit, path and inclusive line range. Each placement gets its own backlink.
Pin files you need after advancing the selected revision. File URLs include
the full commit ID. Documentation, directories and the home page track the
current selection. The history window governs which commit pages are available.
A missing pin fails the build if a published article still cites the file.

## How a build works

`berlin_git::capture(&path, &config)` returns a `Snapshot` from a local
repository. `Operation::LoadGit` produces one typed artifact. Rust callers
pass a vector of shared snapshots to `PublicationCatalog::with_sources`
alongside document batches, external resources, options and URL mappings.
`StandardComposition::Repository(id)`, `NotebookConfig::repositories` and
`SiteSpec::add_repository` all expand through `SiteAssembly`. Rhai sees a
resource descriptor and its revision. Blobs and patches stay in Rust.

Each repository counts once against source selection. File, directory,
documentation, commit and download routes share the site's collision and
occurrence limits. Portable routes escape uppercase letters, underscores and
special bytes as underscore plus lowercase hex. Long components use a digest.
Follow generated links instead of reconstructing URLs from filenames.

The renderer keeps ordinary outputs, including search, within their original
16 MiB default. Git routes have one additional pool shared by all mounts, eight
times the configured output limit (128 MiB by default). Each Git file still
has the single-output limit. The current renderer retains the bounded output
in memory before the normal transaction installs it. Exceeding a limit stops
the build. Reduce the selection or turn off the archive. Production URL,
asset and release checks still run on the combined site.

Repository Markdown escapes raw HTML. Source and diff text are inert.
Image references can use selected raster images and a restricted subset of
SVG geometry. Other images fall back to text. Mermaid fences remain source
examples. Localhost links remain tutorial text. Declare intentional same-origin
destinations outside a project prefix explicitly, as in Berlin's
[notebook links](../support/berlin-site/notebook.yaml).

The site records selected repositories, policy digests, tags and citations in
`publication.json`. Release sealing covers those bytes. Git files do not become
article editions or social announcement candidates.

## Rehearse Berlin's production release

Use a separate, verified local copy of the public `sekaiser/berlin` repository
with a full `main` branch. From the implementation checkout run the following
command, substituting the path to that copy.

```sh
nix develop --command support/build-berlin-site /path/to/public-berlin 52425a3693b6147bf8f9a10b46e378e136b9f429
```

The [script](../support/build-berlin-site) creates an isolated project, copies
the [site definition](../support/berlin-site/berlin.pipeline.rhai), clones the
local input as a bare repository and verifies the commit belongs to its
`main` history. Confirm the provenance of that local copy separately. The
script runs the following commands with its own `BERLIN_DIR` and theme path.

```sh
bln check --pipeline site --json
bln build --production --pipeline site
release=$(bln release --production --pipeline site)
bln release-plan "$release"
```

It prints the project and sealed site paths. Repeat with the same Berlin binary,
Git version, theme, source and tags. Compare the release IDs and the two
`.berlin/releases/<id>/manifest.json` files. For comparisons inside one project,
seal a second revision and use `bln release-diff OLD_ID NEW_ID --json`.

The reviewed commit has 516 files. The definition selects the whole tree and
eight first-parent commits to bound patch size. It discovers eligible tags and
includes the clone URL and source archive. The
[example article](../support/berlin-site/content/listing-anchors.md) stays pinned
to lines 308–326 of the original listing implementation even when a newer
commit is selected. Verify the source archive includes `LICENSE`, `NOTICE`
and `cli/THIRD_PARTY_NOTICES.txt`. Check the generated `licenses/berlin/`
files separately. Compare the final artifact with the
[Pages limits](https://docs.github.com/en/pages/getting-started-with-github-pages/github-pages-limits).

The destination is `https://sekaiser.github.io/berlin/`. Rehearsal stops at
local inspection. The owner must separately configure an existing dedicated
`gh-pages` branch and Pages at its root before using the
[confirmed deployment workflow](website-releases.md). Publishing replaces
the entire branch tree with the sealed site. Git hosting and collaboration
remain on GitHub.
