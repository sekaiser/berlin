# Berlin development

Berlin is a local-first publishing tool. Use [the README](README.md) for user
workflows and [the architecture guide](ARCHITECTURE.md) for component boundaries.
Exercise builds and publishing adapters with the synthetic projects under
`support/fixtures/`. Keep personal sources, publishing state, credentials, and
local reports out of the source repository. Get explicit authorization before
publishing or deploying an actual site or post.

## Development commits on `local`

Use `local` for development commits, including agent work. Keep that branch
local. When asked to commit, stage one independently reviewable slice at a
time. Include related code, tests, and docs. Review the staged diff and run
the relevant checks before committing.

## Release commits on `main`

Squash reviewed changes from `local` onto the existing `main` history. Push
only `main` to `sekaiser/berlin` when asked. Before pushing, verify the remote
and its visibility, review the outgoing files and commits, and check author
and committer timestamps. Use the actual commit time.

On regular workdays, set up the remote, create release commits, and push only
after 18:00 Europe/Berlin time. Weekends, bank holidays, and the maintainer's
holidays are exempt. Follow Berlin's separate publication workflow for
website and channel releases.

## Unix engineering

Use `$unix-engineering` for substantive changes to component boundaries, CLI or
data contracts, state representation, failure behavior, or performance. Choose
the simplest design that preserves the applicable contracts and resource
bounds. Check the effect on callers, operations, and recovery.

Select verification from the actual change and claim. Use the existing checks
and evidence workflow. Keep the repository's lint, type-model review, CRAP
threshold, and qualification requirements wherever they apply. Routine edits
use the repository's usual checks.

## Duplicate code review

Compare added and modified code with the existing implementation. Use
`git diff` and `rg` to find related parsers, validators, renderers, and fixtures.
Reuse existing logic when behavior and failure rules match. Report actionable
duplicates that remain with both source locations and why they stay separate.

## Rust type-model review

Before each Rust commit, use `git diff --cached` to review the change against
its callers and existing types. Resolve semantic distinctions at the earliest
boundary with sufficient information. Prefer existing types and standard
traits such as `FromStr` and `TryFrom`. Introduce a custom trait when concrete
callers benefit from shared behavior. Keep runtime checks for facts that
depend on the selected document, project, or publishing destination.

## Build and test

Use `nix develop` for the pinned development toolchain. Keep Cargo outputs in
the checkout's `target/` directory.

```sh
cargo fmt --all -- --check
cargo build --locked
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Use the [README checks](README.md#development) for JavaScript, themes, and
publishing integration. Run `nix develop --command support/check` when a
change needs the full synthetic-project acceptance check.

## CRAP quality gate

Every production Rust function must score at or below 10. Enable the versioned
pre-commit hook once per checkout.

```sh
git config --local core.hooksPath .githooks
```

The hook runs for staged Rust changes and changes to build or test inputs.
Stage or set aside other build and test inputs first so coverage reflects the
commit. Run the same check manually with
`nix develop .#quality --command ./tools/check-crap`. Reports go under `target/crap/`.

The quality shell adds the pinned TeX and Pandoc toolchain to the standard
development shell. The coverage run includes the synthetic Org, paper, and graphics
integration tests and runs the two synthetic rendering examples. Install
`cargo-crap` separately and put it on `PATH` or in Cargo’s bin directory.
