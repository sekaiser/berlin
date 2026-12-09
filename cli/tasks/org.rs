use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Error;
use anyhow::bail;

use super::{SourceFile, origins};

const DEFAULT_EXPORTER: &str = include_str!("../../support/ox-hugo/export.el");

/// Existing project overrides remain supported; ordinary projects use the bundled adapter.
pub(super) fn exporter_override(project_root: &Path) -> Option<PathBuf> {
    let path = project_root.join("support/ox-hugo/export.el");
    path.exists().then_some(path)
}

#[derive(Debug, Eq, PartialEq)]
struct Export {
    source: PathBuf,
    /// Physical location of the staged Markdown output.
    destination: PathBuf,
    /// Final project location used for reporting and source identity.
    published_path: PathBuf,
}

pub(super) struct ExportOptions<'a> {
    pub backend: &'a str,
    pub section: &'a str,
    pub dry_run: bool,
    pub captured: Option<&'a [SourceFile]>,
}

pub(super) fn export(
    project: &crate::project::Project,
    output_root: &Path,
    sources: &[PathBuf],
    output_directory: &Path,
    options: ExportOptions<'_>,
    consumed: &mut Vec<super::receipt::ConsumedInput>,
) -> Result<Vec<SourceFile>, Error> {
    let ExportOptions {
        backend,
        section,
        dry_run,
        captured,
    } = options;
    let project_root = project.root();
    if backend != "ox-hugo" {
        bail!("Unsupported Org export backend '{backend}'");
    }

    validate_section(section)?;
    let workspace = output_root.join(output_directory);
    let content = Path::new("content").join(section);
    let exports = plan_exports(
        sources,
        &workspace.join(&content),
        &project_root.join(output_directory).join(&content),
    )?;
    report_exports(project_root, &exports, dry_run);
    if dry_run {
        return Ok(Vec::new());
    }

    run_ox_hugo(project, &workspace, section, &exports, captured, consumed)?;
    read_exported_sources(exports)
}

fn plan_exports(
    sources: &[PathBuf],
    staged_output_directory: &Path,
    published_output_directory: &Path,
) -> Result<Vec<Export>, Error> {
    if sources.is_empty() {
        bail!("Org source pattern matched no files");
    }

    let exports = sources
        .iter()
        .map(|source| {
            Ok(Export {
                source: source.clone(),
                destination: markdown_path_for_org_source(source, staged_output_directory)?,
                published_path: markdown_path_for_org_source(source, published_output_directory)?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut destinations = HashMap::new();
    for export in &exports {
        if let Some(previous) = destinations.insert(&export.destination, &export.source) {
            bail!(
                "Org sources '{}' and '{}' both export to '{}'",
                previous.display(),
                export.source.display(),
                export.destination.display()
            );
        }
    }
    Ok(exports)
}

fn report_exports(project_root: &Path, exports: &[Export], dry_run: bool) {
    for export in exports {
        println!(
            "{} {} -> {}",
            if dry_run { "would export" } else { "exporting" },
            relative_or_absolute(project_root, &export.source).display(),
            relative_or_absolute(project_root, &export.published_path).display(),
        );
    }
}

fn validate_section(section: &str) -> Result<(), Error> {
    if section.is_empty()
        || section
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || section.contains(['\\', ':'])
    {
        bail!("Ox-Hugo section must be a confined relative path");
    }
    Ok(())
}

fn run_ox_hugo(
    project: &crate::project::Project,
    output_root: &Path,
    section: &str,
    exports: &[Export],
    captured: Option<&[SourceFile]>,
    consumed: &mut Vec<super::receipt::ConsumedInput>,
) -> Result<(), Error> {
    std::fs::create_dir_all(output_root.join("content").join(section))?;
    std::fs::create_dir_all(output_root.join("static"))?;
    let workspace = ExportWorkspace::stage(project, captured, consumed)?;
    workspace.export(output_root, section, exports)?;
    let source_map = workspace.source_map.path();
    if let Some(captured) = captured {
        verify_exporter_inputs(captured, source_map)?;
    }
    // Navigation is optional and local. Exact export hashes keep a failed
    // transaction's maps inert.
    if let Err(error) = store_origins(project, exports, source_map) {
        log::warn!("Exported Markdown, but could not store Org navigation: {error:#}");
    }
    Ok(())
}

struct ExportWorkspace {
    _directory: tempfile::TempDir,
    adapter: PathBuf,
    input_snapshot: Option<PathBuf>,
    source_map: tempfile::NamedTempFile,
}

impl ExportWorkspace {
    fn stage(
        project: &crate::project::Project,
        captured: Option<&[SourceFile]>,
        consumed: &mut Vec<super::receipt::ConsumedInput>,
    ) -> Result<Self, Error> {
        let directory = tempfile::tempdir()?;
        let adapter = stage_exporter(project, directory.path(), consumed)?;
        let input_snapshot = captured
            .map(|sources| write_input_snapshot(directory.path(), sources))
            .transpose()?;
        let source_map = tempfile::NamedTempFile::new()?;
        Ok(Self {
            _directory: directory,
            adapter,
            input_snapshot,
            source_map,
        })
    }

    fn export(&self, output_root: &Path, section: &str, exports: &[Export]) -> Result<(), Error> {
        let emacs = std::env::var("BERLIN_EMACS").unwrap_or_else(|_| "emacs".into());
        run_exporter(
            &emacs,
            &self.adapter,
            output_root,
            section,
            exports,
            self.input_snapshot.as_deref(),
            self.source_map.path(),
        )
    }
}

fn stage_exporter(
    project: &crate::project::Project,
    workspace: &Path,
    consumed: &mut Vec<super::receipt::ConsumedInput>,
) -> Result<PathBuf, Error> {
    let script = workspace.join("export.el");
    if let Some(override_path) = exporter_override(project.root()) {
        stage_local_exporter(&override_path, workspace, consumed)?;
    } else {
        for (name, source) in [
            ("export.el", DEFAULT_EXPORTER),
            (
                "references.el",
                include_str!("../../support/ox-hugo/references.el"),
            ),
            (
                "code-results.el",
                include_str!("../../support/ox-hugo/code-results.el"),
            ),
        ] {
            std::fs::write(workspace.join(name), source)?;
        }
    }
    Ok(script)
}

fn stage_local_exporter(
    override_path: &Path,
    workspace: &Path,
    consumed: &mut Vec<super::receipt::ConsumedInput>,
) -> Result<(), Error> {
    let parent = override_path.parent().context("exporter has no parent")?;
    for name in ["export.el", "references.el", "code-results.el"] {
        let source = parent.join(name);
        if source.is_file() {
            let bytes = std::fs::read(&source)?;
            std::fs::write(workspace.join(name), &bytes)?;
            consumed.push(super::receipt::ConsumedInput::new(
                source,
                format!("org-exporter/{name}"),
                &bytes,
            ));
        }
    }
    Ok(())
}

fn write_input_snapshot(workspace: &Path, captured: &[SourceFile]) -> Result<PathBuf, Error> {
    let inputs = captured.iter().map(|source| {
        let path = source.path.canonicalize()?.to_string_lossy().into_owned();
        Ok((path, serde_json::json!({"text":source.text,"sha256":origins::digest(source.text.as_bytes())})))
    }).collect::<Result<std::collections::BTreeMap<_, _>, Error>>()?;
    let input_snapshot = workspace.join("inputs.json");
    std::fs::write(&input_snapshot, serde_json::to_vec(&inputs)?)?;
    Ok(input_snapshot)
}

fn run_exporter(
    emacs: &str,
    script: &Path,
    output_root: &Path,
    section: &str,
    exports: &[Export],
    input_snapshot: Option<&Path>,
    source_map: &Path,
) -> Result<(), Error> {
    let mut command = Command::new(emacs);
    command
        .env("BERLIN_ORG_SOURCE_MAP", source_map)
        .arg("--batch")
        .arg("--load")
        .arg(script)
        .arg("--berlin-export-org")
        .arg(output_root)
        .arg(section);
    if let Some(input_snapshot) = input_snapshot {
        command.env("BERLIN_ORG_INPUT_SNAPSHOT", input_snapshot);
    }
    command.args(exports.iter().map(|export| &export.source));

    let status = command
        .status()
        .with_context(|| format!("Failed to start Emacs using '{emacs}'"))?;
    if !status.success() {
        bail!("Ox-Hugo export failed with {status}");
    }
    Ok(())
}

fn verify_exporter_inputs(captured: &[SourceFile], source_map: &Path) -> Result<(), Error> {
    let emitted: origins::ExportOrigins = serde_json::from_slice(&std::fs::read(source_map)?)
        .context("Org exporter must report consumed source snapshots")?;
    for source in captured {
        let emitted = emitted
            .documents
            .iter()
            .find(|origin| origin.source.canonicalize().ok() == source.path.canonicalize().ok())
            .context("Org exporter omitted a captured source")?;
        if emitted.source_hash != origins::digest(source.text.as_bytes()) {
            bail!("Org exporter did not consume the captured source snapshot");
        }
    }
    Ok(())
}

fn store_origins(
    project: &crate::project::Project,
    exports: &[Export],
    file: &Path,
) -> Result<(), Error> {
    let origins: origins::ExportOrigins = serde_json::from_slice(&std::fs::read(file)?)?;
    if origins.schema_version != 1 {
        bail!("Unsupported Org origin schema");
    }
    for mut origin in origins.documents {
        let export = matching_export(exports, &origin)?;
        origin.source = export.source.clone();
        origins::store(project, &export.published_path, origin)?;
    }
    Ok(())
}

fn matching_export<'a>(
    exports: &'a [Export],
    origin: &origins::ExportOrigin,
) -> Result<&'a Export, Error> {
    let source = origin.source.canonicalize()?;
    let markdown = origin.markdown.canonicalize()?;
    let export = exports
        .iter()
        .find(|export| {
            export
                .destination
                .canonicalize()
                .is_ok_and(|path| path == markdown)
                && export
                    .source
                    .canonicalize()
                    .is_ok_and(|path| path == source)
        })
        .context("Org origin does not match a declared export")?;
    verify_origin_bytes(export, origin)?;
    Ok(export)
}

fn verify_origin_bytes(export: &Export, origin: &origins::ExportOrigin) -> Result<(), Error> {
    if origins::digest(&std::fs::read(&export.destination)?) != origin.markdown_hash
        || origins::digest(&std::fs::read(&export.source)?) != origin.source_hash
    {
        bail!("Org or Markdown changed while exporting source navigation");
    }
    Ok(())
}

fn read_exported_sources(exports: Vec<Export>) -> Result<Vec<SourceFile>, Error> {
    exports
        .into_iter()
        .map(|export| SourceFile::read_with_uri_path(export.destination, &export.published_path))
        .collect()
}

/// Maps an Org source filename to a Markdown path in the output directory.
/// Source subdirectories are not preserved; only the final extension is replaced.
fn markdown_path_for_org_source(
    org_source: &Path,
    output_directory: &Path,
) -> Result<PathBuf, Error> {
    let file_name = org_source
        .file_name()
        .context("Org source has no file name")?;
    let markdown_path = output_directory.join(file_name).with_extension("md");
    Ok(markdown_path)
}

fn relative_or_absolute<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_uses_source_basename() {
        let destination = markdown_path_for_org_source(
            Path::new("/project/data/20230520134122-test.org"),
            Path::new("/project/content/notes"),
        )
        .unwrap();

        assert_eq!(
            destination,
            Path::new("/project/content/notes/20230520134122-test.md")
        );
    }

    #[test]
    fn destination_preserves_intermediate_filename_suffixes() {
        let destination = markdown_path_for_org_source(
            Path::new("/project/data/article.en.org"),
            Path::new("/project/content/notes"),
        )
        .unwrap();

        assert_eq!(
            destination,
            Path::new("/project/content/notes/article.en.md")
        );
    }

    #[test]
    fn destination_requires_a_source_filename() {
        let error =
            markdown_path_for_org_source(Path::new("/"), Path::new("/project/content/notes"))
                .unwrap_err();

        assert_eq!(error.to_string(), "Org source has no file name");
    }

    #[test]
    fn dry_run_does_not_require_emacs_or_existing_outputs() {
        let sources = vec![PathBuf::from("/project/data/article.org")];
        let result = export(
            &crate::project::Project::new("/project".into(), vec![]),
            Path::new("/staging"),
            &sources,
            Path::new("content/notes"),
            ExportOptions {
                backend: "ox-hugo",
                section: "notes",
                dry_run: true,
                captured: None,
            },
            &mut vec![],
        )
        .unwrap();

        assert!(result.is_empty());
    }

    #[test]
    fn plans_staged_and_published_paths_separately() {
        let source = PathBuf::from("/project/data/article.en.org");
        let exports = plan_exports(
            std::slice::from_ref(&source),
            Path::new("/staging/content/notes"),
            Path::new("/project/content/notes"),
        )
        .unwrap();

        assert_eq!(
            exports,
            vec![Export {
                source,
                destination: PathBuf::from("/staging/content/notes/article.en.md"),
                published_path: PathBuf::from("/project/content/notes/article.en.md"),
            }]
        );
    }

    #[test]
    fn planning_requires_sources() {
        let error = plan_exports(&[], Path::new("/staging"), Path::new("/project")).unwrap_err();
        assert_eq!(error.to_string(), "Org source pattern matched no files");
    }

    #[test]
    fn reads_staged_content_with_published_identity() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("staged.md");
        let published_path = root.path().join("published.md");
        std::fs::write(&destination, "Exported Markdown").unwrap();

        let sources = read_exported_sources(vec![Export {
            source: root.path().join("source.org"),
            destination: destination.clone(),
            published_path: published_path.clone(),
        }])
        .unwrap();

        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].path, destination);
        assert_eq!(sources[0].text, "Exported Markdown");
        assert_eq!(
            sources[0].uri,
            url::Url::from_file_path(published_path)
                .unwrap()
                .to_string()
        );
    }

    #[test]
    fn dry_run_rejects_unsafe_hugo_sections() {
        for section in [
            "",
            ".",
            "..",
            "../notes",
            "/notes",
            "notes/../../escape",
            "notes\\escape",
            "notes//child",
        ] {
            let error = export(
                &crate::project::Project::new("/project".into(), vec![]),
                Path::new("/staging"),
                &[PathBuf::from("/project/data/article.org")],
                Path::new(".berlin/generated/org"),
                ExportOptions {
                    backend: "ox-hugo",
                    section,
                    dry_run: true,
                    captured: None,
                },
                &mut vec![],
            )
            .unwrap_err();

            assert_eq!(
                error.to_string(),
                "Ox-Hugo section must be a confined relative path"
            );
        }
    }

    #[test]
    fn duplicate_source_basenames_are_rejected() {
        let sources = vec![
            PathBuf::from("/project/data/one/article.org"),
            PathBuf::from("/project/data/two/article.org"),
        ];

        let error = export(
            &crate::project::Project::new("/project".into(), vec![]),
            Path::new("/staging"),
            &sources,
            Path::new("content/notes"),
            ExportOptions {
                backend: "ox-hugo",
                section: "notes",
                dry_run: true,
                captured: None,
            },
            &mut vec![],
        )
        .unwrap_err();

        assert!(error.to_string().contains("both export to"));
    }
}
