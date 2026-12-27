# Local Git snapshots

Berlin reads a self-contained checkout or bare repository through the local Git
executable. Use the pinned shell with `nix develop`. Outside that shell, use
a Git version supporting `--no-lazy-fetch` and the Unix paths used by Berlin.
Run the offline fixture suite with `cargo test --locked -p berlin_git`.
The tests create disposable repositories including merges, annotated tags,
path changes and a shallow clone. They do not use the project’s own history.

## Selection

Choose a unique ASCII `id` and an explicit `revision`. Use a full lowercase
commit ID, `refs/heads/main` or a tag such as `refs/tags/v1`. Berlin resolves it
once. Uncommitted edits, the index and later branch movement cannot change the
selected tree. A new build can select a newer commit. Local ref or tag changes
are watch inputs for a branch, a tag or a publication with tag discovery.

- `include` and `exclude` accept literal relative paths. Each names one file
  or a subtree. An empty inclusion list selects the tree. Exclusions win.
  A move across the boundary appears in the patch as an addition or deletion.
- `history` is the maximum first-parent commit count, newest first. The default
  is zero. Merge patches compare with parent one. The root compares with the
  empty tree. `complete: true` requires reaching the root within that count,
  using the implementation maximum if the count is zero. History requires a
  non-shallow repository. A missing required object fails capture.
- `authors` and `messages` opt into author names and subject lines independently.
  Review them before publication. Filtering a path cannot remove its name
  from prose. Dates are the recorded author dates. `tags` selects tag names
  pointing at the tip or published history, including annotated tags.
- `pins` contains pairs of `commit` and `path`. Use a full commit ID reachable
  from the selected revision. A pin keeps the exact selected file available
  across revisions, even after a rename. It does not expose a historical tree
  or expand a history window. Only commits in the window have diff pages.
  The source page’s revision link stays usable across later releases while
  the file remains at the selected tip or its exact commit and path remain
  pinned. See [Git references](git-references.md) for a working example.
- `clone_url` accepts a public HTTPS address without credentials, query or
  fragment. Berlin never supplies it from a local remote. `archive` produces
  an uncompressed, deterministic ustar download of current regular files.
  Entries retain executable status. Symlinks, submodules and Git LFS pointers
  are represented in the browser and omitted from the archive. A large file or
  unrepresentable archive path fails archive creation.

### Review the disclosure scope

Approval to publish a path also covers that path at each selected revision.
A patch may contain deleted lines or a symlink target absent from the current
tree. Review patches, selected tag names, author names, subjects, full pinned
files and the archive before sharing a release. Neither path filtering nor
repository selection performs redaction. A clone address opens a separate
repository with its own access policy and history.

## Execution and limits

Git handles packed objects, ref resolution and patch generation. This keeps
Berlin independent of a second Git implementation. Builds need an installed
Git binary, and a different Git version may format patches differently. Use
a controlled local Git installation and repository administration directory.
Git still reads the repository’s own local configuration. Treat the local
object database and administrative files as publisher-managed inputs.
Berlin clears inherited Git settings, disables global and system configuration,
replacement objects, lazy fetching, hooks, external diff and text conversion.
It does not check out files, execute filters, recurse into submodules or
follow tracked symlinks. The archive is built from the captured bytes so
export substitutions cannot alter the selection. Shared object stores and
linked worktrees are unsupported.

| Per source | Limit |
| --- | --- |
| Published current files | 4,096 |
| Tree listing | 4 MiB |
| Readable regular blob | 4 MiB, larger files show metadata only |
| Total blob bytes including pins | 32 MiB |
| Inclusion and exclusion selectors | 128 combined |
| Historical pins | 128 |
| First-parent commits | 256 |
| Log and tag listings | 2 MiB and 1 MiB respectively |
| Patch bytes | 4 MiB per commit, 16 MiB per source |

The limits constrain captured data. They do not measure Git process memory.
Use UTF-8 filenames without control characters or backslashes. Unsupported
names and exceeded budgets fail before installation. Narrow the declared scope
or history to correct a budget error. The site’s rendering and release limits
also apply.
