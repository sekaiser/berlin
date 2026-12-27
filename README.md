![Black-and-white illustration of the Berlin skyline](images/berlin-header.svg)

# Berlin

I write in Emacs and keep my notes in Org mode. When I move a section or rename a file, I want to know which links I’ve broken before anyone else finds them.

I built Berlin in Rust to publish [my engineering notebook](https://sekaiser.github.io/). It checks references, turns the notes into a static website and builds the [search index](https://sekaiser.github.io/search.html) and [RSS feed](https://sekaiser.github.io/rss.xml) alongside it. I can preview the result locally, make corrections and choose exactly which version to publish.

## Try it

My notes live outside this repository. The [example project](support/fixtures/publishing/) has its own [Org article](support/fixtures/publishing/data/article.org), a diagram, a CSV attachment and a [publishing script](support/fixtures/publishing/berlin.pipeline.rhai). It uses the same publishing tools with a much smaller set of inputs.

The walkthrough uses Nix with flakes enabled. The development shell supplies Rust, Node.js, Emacs and ox-hugo. For a project that starts with Markdown, you can build the CLI with stable Rust alone.

```sh
git clone https://github.com/sekaiser/berlin.git
cd berlin
nix develop
```

Inside the development shell, run these commands from the repository root. They copy the example to a temporary directory so you can edit it freely.

```sh
cargo build --locked --bin bln
BERLIN_DIR=$(mktemp -d) || exit 1
export BERLIN_DIR
export BERLIN_THEME_DIR="$PWD/themes"
cp -R support/fixtures/publishing/. "$BERLIN_DIR/"
mkdir -p "$BERLIN_DIR/support"
cp -R support/ox-hugo "$BERLIN_DIR/support/"

target/debug/bln build --pipeline org
target/debug/bln check --pipeline site
target/debug/bln serve --pipeline site --port 8081
```

Open [the example article](http://localhost:8081/notes/example-article.html). Follow the reference below the Rust listing back to the line it describes. Then open [the former address](http://localhost:8081/notes/former-example-article.html). It should take you to the same article.

### Change the title and keep the link

Stop the server with Ctrl-C. Open `$BERLIN_DIR/data/article.org` and change only the title. These are the original lines from the example.

```org
#+TITLE: Example article
#+HUGO_SLUG: example-article
#+HUGO_CUSTOM_FRONT_MATTER: :previous_slugs '("former-example-article")
```

Run the following in the same shell.

```sh
target/debug/bln build --pipeline org
target/debug/bln build --pipeline site
target/debug/bln build --pipeline linkedin
target/debug/bln serve --pipeline site --port 8081
```

Reload the original address. The heading should change while the URL stays put. The LinkedIn build writes a local draft. It sends nothing.

| Look under `$BERLIN_DIR` | What you’ll find |
| --- | --- |
| `.berlin/generated/org/content/notes/article.md` | The Markdown exported from Org |
| `_site/notes/example-article.html` | The page at its explicit slug |
| `_site/notes/former-example-article.html` | The redirect from the previous slug |
| `.berlin/linkedin/manifest.json` | The local draft manifest |
| `.berlin/receipts/` | Input and output hashes and diagnostics for each build |

**If an edit doesn’t show up**, check the exported Markdown first. The website and draft pipelines read the last successful export. Even `serve --watch` on the site pipeline won’t run the Org exporter for you.

## How it works

The example defines three pipelines in [`berlin.pipeline.rhai`](support/fixtures/publishing/berlin.pipeline.rhai). The first one is just three lines.

```rhai
pipeline org {
    output export_org(load_org("data/*.org"), "ox-hugo", ".berlin/generated/org", "notes");
}
```

Emacs and ox-hugo export the Org files without executing the source examples. If you already write Markdown, start at the next step.

```mermaid
flowchart TD
    O["Org files and attachments"]
    M["Markdown"]
    D["Typed documents"]
    X["External reading list"]
    C["Shared catalog"]
    N["Notebook composition"]
    T["Article draft"]
    H["HTML, assets and search index"]
    L["Local draft and manifest"]
    O -->|"Emacs and ox-hugo"| M
    M -->|"Parse blocks, links and metadata"| D
    D -->|"Local notes"| C
    X -->|"Selected resources"| C
    C -->|"Select and arrange"| N
    C -->|"Select an article"| T
    N -->|"Tera templates"| H
    T -->|"Text renderer"| L
```

Berlin parses Markdown into headings, paragraphs, links, code blocks and other typed elements. It keeps track of where they came from. A catalog brings those documents together with resources such as articles by other authors that I want to include in a reading list.

I use [Rhai](docs/unified-publications.md) to describe which documents belong in a publication and how to arrange them. Rust defines the operations and checks that their inputs and outputs fit together before the pipeline runs. The [notebook theme](themes/notebook/README.md) supplies Tera templates for HTML. The text renderer can make a short draft from the same material without having to strip navigation, markup and styling from a web page.

The two branches share a catalog definition. Each pipeline runs separately. Use `target/debug/bln plan --pipeline site` to inspect the graph or `target/debug/bln build --pipeline site --dry-run` to preview its effects.

## Publish a repository

A [Git publication](docs/git-publications.md) turns a local repository into a static site with a README, file browser, documentation and selected commit diffs. The same source can live inside a notebook. An article can [quote lines from an exact commit](docs/git-references.md) and link readers back to the file. The file links back to each passage.

[Berlin’s own site definition](support/berlin-site/berlin.pipeline.rhai) pairs the source tree with a short article about how Berlin anchors code listings.

## What gets published

I often keep editing a note after I’ve published it. When I prepare an announcement, I want to quote the version readers can see, even if the draft in Emacs has moved on.

```mermaid
flowchart TD
    C["Website pipeline"]
    P["Local preview"]
    S["Sealed release"]
    W["GitHub Pages branch"]
    D["Local channel package"]
    A["LinkedIn post"]
    V["Unpublished DEV draft"]
    M["X or Substack"]
    C -->|"serve"| P
    C -->|"release"| S
    S -->|"Confirm and publish"| W
    S -->|"Prepare from captured article"| D
    D -->|"Approve and send"| A
    D -->|"Create draft"| V
    D -->|"Publish by hand"| M
```

For a project with a [GitHub Pages destination](docs/website-releases.md), `bln release` builds a separate local copy and gives it an ID. The manifest records the destination, the files and their hashes. `bln release-plan` lets me inspect that release. Publishing requires explicit confirmation of the ID and uses the captured files without rebuilding them.

**Use a dedicated `gh-pages` branch.** Publishing replaces its entire file tree, including removing files absent from the release. My [published notebook](https://github.com/sekaiser/sekaiser.github.io/tree/gh-pages) contains the generated site. The example project has no deployment destination.

There are two ways to prepare text for another platform. The example’s `linkedin` pipeline makes a draft from the current export. A [channel package](docs/channel-publishing.md) uses the article captured in a sealed release, so later edits won’t slip into the announcement.

[LinkedIn delivery](docs/linkedin-publishing.md) publishes a real post with the approved text and teaser image. DEV delivery creates an unpublished draft. X and [Substack](docs/substack-publishing.md) use manual delivery. Remote article synchronisation and audience metrics imports are still pending.

## Working on your own notebook

Berlin is experimental. I keep my [publishing project](docs/local-publishing.md), authoring files and local history separate from the tool. A project can declare named source directories outside its root. Generated outputs stay inside the project. Treat raw HTML in authored documents as trusted input.

| Task | Where to start |
| --- | --- |
| Find broken references while editing | [Authoring checks](docs/authoring-check.md) and [Emacs integration](docs/emacs-authoring.md) |
| Arrange a reading list or select excerpts | [Composable publications](docs/composable-publications.md) |
| Publish technical material | [Code listings](docs/code-listings.md), [equations](docs/mathematics.md), [LaTeX diagrams](docs/diagrams.md) and [papers](docs/papers.md) |
| Help readers find an article | [Search](docs/notebook-search.md), [RSS](docs/rss.md) and [stable URLs](docs/stable-urls.md) |
| Review drafts and follow revisions | [Article review](docs/article-review.md), [SQLite history](docs/lifecycle-state.md) and [announcements](docs/announcement-workflow.md) |
| Explore the implementation | [Architecture](ARCHITECTURE.md), [build caching](docs/build-caching.md) and [documentation index](docs/README.md) |

## Development

From the repository root, stop the preview server and leave the temporary project context before running the checks.

```sh
unset BERLIN_DIR BERLIN_THEME_DIR
cargo fmt --all -- --check
cargo build --locked
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
node --test support/web/code-controls.test.cjs support/web/search.test.cjs support/web/redirect.test.cjs
```

For the full [acceptance check](support/check), including a real Org export, the website and local drafts, run `nix develop --command support/check` from outside the development shell. Berlin compiles CSS with Lightning CSS in Rust. No npm installation is required.

## License

Berlin is [source-available](LICENSE), not open source. Personal and other
noncommercial use is permitted under the license, including publishing generated
websites and posts.

An unmonetized personal technical blog is permitted despite incidental
professional visibility; deliberate business promotion requires permission.
Lawfully generated output may remain online and later be monetized without
running Berlin again. Further business use of Berlin requires authorization.

Using Berlin to conduct or support business requires **explicit written approval
from Sebastian Kaiser or a commercial license**. This includes internal business
tools, company websites, client work, and evaluation for a business deployment,
even when Berlin itself is not sold.

The license also sets conditions for redistribution, contributions, and AI use.
It permits building and testing solely to prepare contributions, including
organizational contributions. If you publish supplied presentation assets or
adapted quick-start examples, preserve their notices and make LICENSE and NOTICE
available with the assets or alongside the hosted output; Berlin does not
copy these files for every output path. Production website builds and sealed
website releases include Berlin's licence and notices under `licenses/berlin/`.
Third-party licenses and previously granted rights remain applicable; see
[NOTICE](NOTICE). Request permission through the
[issue tracker](https://github.com/sekaiser/berlin/issues).

Retained Deno-derived CLI code carries its
[MIT notice](cli/THIRD_PARTY_NOTICES.txt); the source-available terms do not
replace that permission or valid earlier MIT grants for Berlin.
