//! Pipeline-owned paper preparation. Sources are snapshots; PDFs stay in the
//! output transaction and compiler scratch files are cleaned automatically.
use super::{
    SourceFile,
    cache::{Artifact, ArtifactCache, CacheKey},
};
use crate::project::Project;
use anyhow::{Context, Error, bail};
use berlin_content::DocumentCollection;
use berlin_document::{ContentId, Document, Metadata, Provenance, PublicationDate, SourceFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

mod figures;
mod sources;
pub(super) mod toolchain;

/// Watch dependency parents so atomic saves and includes outside the main file's
/// directory are observed. Invalid drafts retain the base watcher until fixed.
pub(crate) fn dependency_directories(project: &Project, pattern: &str) -> Vec<std::path::PathBuf> {
    load(project, pattern)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|source| {
            source
                .snapshot
                .dependencies
                .into_iter()
                .map(|file| file.path)
                .chain(source.snapshot.resources.into_iter().map(|file| file.path))
                .filter_map(|path| path.parent().map(Path::to_path_buf))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(super) struct Source {
    pub text: SourceFile,
    pub snapshot: sources::Snapshot,
    id: ContentId,
    published: PublicationDate,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicationMetadata {
    id: Option<String>,
    published: Option<PublicationDate>,
}

pub(super) fn load(project: &Project, pattern: &str) -> Result<Vec<Source>, Error> {
    let (root, _) = crate::util::fs::source_location(project, pattern)?;
    let root = root.canonicalize()?;
    let namespace = if pattern.starts_with('@') {
        pattern.split('/').next().unwrap_or_default()
    } else {
        ""
    };
    let mut sources = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for path in crate::util::fs::load_files(project, pattern)? {
        let source = Source::load(path, &root, namespace)?;
        if !ids.insert(source.id.clone()) {
            return Err(invalid_paper_id(&source.id, &source.text.path));
        }
        sources.push(source);
    }
    if sources.is_empty() {
        bail!("LaTeX pattern '{pattern}' matched no source files");
    }
    Ok(sources)
}

fn metadata(source: &str) -> Result<PublicationMetadata, Error> {
    let mut found = None;
    for line in source.lines() {
        if let Some(json) = line.trim_start().strip_prefix("% berlin:") {
            if found.is_some() {
                bail!("only one % berlin: metadata line is allowed");
            }
            found = Some(serde_json::from_str(json)?);
        }
    }
    Ok(found.unwrap_or_default())
}

fn read_source(path: std::path::PathBuf) -> Result<SourceFile, Error> {
    if fs::metadata(&path)?.len() > 16 * 1024 * 1024 {
        bail!("source exceeds 16 MiB: {}", path.display());
    }
    SourceFile::read(path)
}

struct CompiledPaper {
    document: Document,
    pdf: Vec<u8>,
    assets: Vec<figures::Asset>,
    cacheable: bool,
}

#[derive(Serialize, Deserialize)]
struct PaperResult {
    document: Document,
    assets: Vec<figures::Asset>,
}

fn invalid_paper_id(id: &ContentId, path: &Path) -> Error {
    anyhow::anyhow!(
        "invalid or duplicate paper ID '{}' in {}",
        id.0,
        path.display()
    )
}

fn paper_id(
    id: Option<String>,
    namespace: &str,
    relative: &Path,
    path: &Path,
) -> Result<ContentId, Error> {
    let relative = relative.to_str().context("LaTeX path is not UTF-8")?;
    let id = ContentId(id.unwrap_or_else(|| format!("latex:{namespace}/{relative}")));
    if id.0.trim().is_empty() || id.0.chars().any(char::is_control) {
        return Err(invalid_paper_id(&id, path));
    }
    Ok(id)
}

fn published_date(
    metadata: Option<PublicationDate>,
    snapshot: &sources::Snapshot,
    path: &Path,
) -> Result<PublicationDate, Error> {
    metadata
        .or_else(|| {
            snapshot
                .details
                .date
                .as_deref()
                .and_then(|date| date.parse().ok())
        })
        .with_context(|| {
            format!(
                "{} needs an ISO date in \\date{{YYYY-MM-DD}} or a % berlin: published field",
                path.display()
            )
        })
}

impl Source {
    fn load(path: std::path::PathBuf, root: &Path, namespace: &str) -> Result<Self, Error> {
        let path = path.canonicalize()?;
        let relative = path.strip_prefix(root).with_context(|| {
            format!(
                "LaTeX source escapes its configured root: {}",
                path.display()
            )
        })?;
        let text = read_source(path.clone())?;
        let snapshot = sources::Snapshot::load(&text, root)
            .with_context(|| format!("invalid LaTeX source {}", path.display()))?;
        let metadata = metadata(&text.text)
            .with_context(|| format!("invalid publication metadata in {}", path.display()))?;
        let published = published_date(metadata.published, &snapshot, &path)?;
        let id = paper_id(metadata.id, namespace, relative, &path)?;
        Ok(Self {
            text,
            snapshot,
            id,
            published,
        })
    }

    fn tools(&self) -> (Option<String>, bool) {
        (
            self.snapshot
                .details
                .bibliography
                .as_ref()
                .map(|_| self.snapshot.details.bibliography_style.clone()),
            self.snapshot.expanded.contains("\\begin{tikzpicture}")
                || self
                    .snapshot
                    .resources
                    .iter()
                    .any(|r| r.relative.extension().is_some_and(|e| e == "pdf")),
        )
    }
}

pub(super) fn compile(
    project_root: &Path,
    sources: &[Source],
    output: &Path,
    url_prefix: &str,
    no_cache: bool,
) -> Result<DocumentCollection, Error> {
    let cache = ArtifactCache::new(project_root);
    let fingerprints = toolchain_fingerprints(sources, no_cache)?;
    let mut documents = Vec::with_capacity(sources.len());
    fs::create_dir_all(output)?;
    for source in sources {
        let key = fingerprints
            .get(&source.tools())
            .map(|tools| cache_key(source, url_prefix, tools))
            .transpose()?;
        let artifact = compile_or_reuse(source, url_prefix, &cache, key.as_ref())?;
        documents.push(materialize_paper(output, artifact)?);
    }
    Ok(DocumentCollection::new(documents).validated()?)
}

fn compile_or_reuse(
    source: &Source,
    url_prefix: &str,
    cache: &ArtifactCache,
    key: Option<&CacheKey>,
) -> Result<Artifact<PaperResult>, Error> {
    let cached = key
        .and_then(|key| cache.load::<PaperResult>(key))
        .filter(|artifact| valid_cached_paper(artifact, source));
    if let Some(artifact) = cached {
        log::info!("Reusing paper {}", source.text.path.display());
        return Ok(artifact);
    }
    log::info!("Compiling paper {}", source.text.path.display());
    let paper = compile_one(source, url_prefix, run)
        .with_context(|| format!("unable to compile {}", source.text.path.display()))?;
    let artifact = Artifact {
        value: PaperResult {
            document: paper.document,
            assets: paper.assets,
        },
        bytes: paper.pdf,
    };
    if paper.cacheable
        && let Some(key) = key
    {
        cache.store(key, &artifact);
    }
    Ok(artifact)
}

fn materialize_paper(output: &Path, artifact: Artifact<PaperResult>) -> Result<Document, Error> {
    // Copy bytes into this run's transaction even on a cache hit.
    fs::write(
        output.join(format!("{}.pdf", digest(&artifact.bytes))),
        &artifact.bytes,
    )?;
    let assets = output.join("assets");
    if !artifact.value.assets.is_empty() {
        fs::create_dir_all(&assets)?;
    }
    for asset in artifact.value.assets {
        if !asset.valid() {
            bail!("invalid cached figure identity");
        }
        fs::write(assets.join(asset.name), asset.bytes)?;
    }
    Ok(artifact.value.document)
}

fn toolchain_fingerprints(
    sources: &[Source],
    no_cache: bool,
) -> Result<std::collections::BTreeMap<(Option<String>, bool), String>, Error> {
    let mut fingerprints = std::collections::BTreeMap::new();
    if no_cache {
        return Ok(fingerprints);
    }
    // A newly added BibTeX paper must not change keys for papers without a
    // bibliography. Probe each required tool set once, not once per source.
    for tools in sources
        .iter()
        .map(Source::tools)
        .collect::<std::collections::BTreeSet<_>>()
    {
        match toolchain::fingerprint(tools.0.as_deref(), tools.1) {
            Ok(Some(value)) => {
                fingerprints.insert(tools, value);
            }
            Err(error) if error.is::<crate::util::process::Interrupted>() => return Err(error),
            result => {
                log::info!("Paper cache disabled: toolchain cannot be verified as immutable");
                if let Err(error) = result {
                    log::debug!("Paper cache probe: {error:#}");
                }
            }
        }
    }
    Ok(fingerprints)
}

fn cache_key(source: &Source, url_prefix: &str, tools: &str) -> Result<CacheKey, Error> {
    CacheKey::new(
        "compile-papers/v2",
        &(
            digest(source.text.text.as_bytes()),
            digest(source.snapshot.expanded.as_bytes()),
            source
                .snapshot
                .resources
                .iter()
                .map(|r| (&r.relative, digest(&r.bytes)))
                .collect::<Vec<_>>(),
            source
                .snapshot
                .dependencies
                .iter()
                .map(|s| (&s.uri, digest(s.text.as_bytes())))
                .collect::<Vec<_>>(),
            &source.text.uri,
            &source.id,
            &source.published,
            url_prefix,
            tools,
        ),
    )
}

fn valid_cached_paper(artifact: &Artifact<PaperResult>, source: &Source) -> bool {
    let document = &artifact.value.document;
    artifact.bytes.starts_with(b"%PDF-")
        && artifact.value.assets.iter().all(figures::Asset::valid)
        && document.id == source.id
        && document.provenance.source == source.text.uri
        && document.provenance.source_hash == digest(source.text.text.as_bytes())
        && document.provenance.source_format == SourceFormat::Latex
        && document.metadata.published.as_ref() == Some(&source.published)
        && document.validate().is_ok()
        && berlin_document_html::Renderer::default()
            .render(document)
            .is_ok()
}

fn compile_one(
    source: &Source,
    url_prefix: &str,
    mut run_tool: impl FnMut(&Path, &str, &[&str]) -> Result<String, Error>,
) -> Result<CompiledPaper, Error> {
    let bibliography = source.snapshot.details.bibliography.is_some();
    let work = prepare_workspace(source)?;
    let aux = run_pdf_compiler(work.path(), bibliography, &mut run_tool)?;
    let figures = figures::prepare(source, work.path(), url_prefix)?;
    let json = run_pandoc(work.path(), &figures.html_source, &mut run_tool)?;
    let bibliography_entries = if bibliography {
        convert_bibliography(work.path(), &mut run_tool)?
    } else {
        Vec::new()
    };
    let pdf = read_pdf(work.path())?;
    let document = import_paper(
        source,
        url_prefix,
        &aux,
        &pdf,
        &json,
        &figures,
        &bibliography_entries,
    )?;
    Ok(CompiledPaper {
        document,
        pdf,
        assets: figures.assets,
        cacheable: toolchain::immutable_inputs(work.path()).unwrap_or(false),
    })
}

fn prepare_workspace(source: &Source) -> Result<tempfile::TempDir, Error> {
    let work = tempfile::Builder::new().prefix("berlin-paper-").tempdir()?;
    fs::write(work.path().join("paper.tex"), &source.snapshot.expanded)?;
    for resource in &source.snapshot.resources {
        let path = work.path().join(&resource.relative);
        fs::create_dir_all(path.parent().context("resource has no parent")?)?;
        fs::write(path, &resource.bytes)?;
    }
    Ok(work)
}

fn run_pdf_compiler(
    work: &Path,
    bibliography: bool,
    run_tool: &mut impl FnMut(&Path, &str, &[&str]) -> Result<String, Error>,
) -> Result<String, Error> {
    let latex_args = [
        "-recorder",
        "-no-shell-escape",
        "-halt-on-error",
        "-interaction=nonstopmode",
        "paper.tex",
    ];
    prepare_latex_references(work, &latex_args, bibliography, run_tool)?;
    run_tool(work, "pdflatex", &latex_args)?;
    let aux_path = work.join("paper.aux");
    let previous_aux = read_text(&aux_path)?;
    run_tool(work, "pdflatex", &latex_args)?;
    let aux = stable_labels(read_text(&aux_path)?, &previous_aux)?;
    verify_latex_log(&read_text(&work.join("paper.log"))?)?;
    Ok(aux)
}

fn prepare_latex_references(
    work: &Path,
    latex_args: &[&str],
    bibliography: bool,
    run_tool: &mut impl FnMut(&Path, &str, &[&str]) -> Result<String, Error>,
) -> Result<(), Error> {
    run_tool(work, "pdflatex", latex_args)?;
    if bibliography {
        run_tool(work, "bibtex", &["paper"])?;
    }
    Ok(())
}

fn stable_labels(aux: String, previous_aux: &str) -> Result<String, Error> {
    if previous_aux != aux {
        bail!("paper labels did not stabilize after compilation");
    }
    Ok(aux)
}

fn verify_latex_log(log: &str) -> Result<(), Error> {
    for warning in [
        "undefined references",
        "multiply defined",
        "Rerun to get",
        "There were undefined citations",
    ] {
        if log.contains(warning) {
            bail!("LaTeX reported {warning}");
        }
    }
    Ok(())
}

fn run_pandoc(
    work: &Path,
    source: &str,
    run_tool: &mut impl FnMut(&Path, &str, &[&str]) -> Result<String, Error>,
) -> Result<String, Error> {
    fs::write(work.join("web.tex"), source)?;
    run_tool(
        work,
        "pandoc",
        &[
            "web.tex",
            "--from=latex+raw_tex+latex_macros",
            "--to=json",
            "--fail-if-warnings",
        ],
    )
}

fn convert_bibliography(
    work: &Path,
    run_tool: &mut impl FnMut(&Path, &str, &[&str]) -> Result<String, Error>,
) -> Result<Vec<berlin_paper::BibliographyEntry>, Error> {
    let mut bibliography_entries = Vec::new();
    let bibtex = read_text(&work.join("paper.bbl"))?;
    for (key, latex) in berlin_paper::bibtex_entries(&bibtex)? {
        fs::write(work.join("bibliography-item.tex"), latex)?;
        let pandoc_json = run_tool(
            work,
            "pandoc",
            &[
                "bibliography-item.tex",
                "--from=latex+raw_tex",
                "--to=json",
                "--fail-if-warnings",
            ],
        )?;
        bibliography_entries.push(berlin_paper::BibliographyEntry { key, pandoc_json });
    }
    Ok(bibliography_entries)
}

fn read_pdf(work: &Path) -> Result<Vec<u8>, Error> {
    let pdf = fs::read(work.join("paper.pdf"))?;
    if !pdf.starts_with(b"%PDF-") {
        bail!("compiler did not produce a PDF");
    }

    Ok(pdf)
}

fn import_paper(
    source: &Source,
    url_prefix: &str,
    aux: &str,
    pdf: &[u8],
    json: &str,
    figures: &figures::Prepared,
    bibliography: &[berlin_paper::BibliographyEntry],
) -> Result<Document, Error> {
    let filename = format!("{}.pdf", digest(pdf));
    let mut ast: serde_json::Value = serde_json::from_str(json)?;
    figures::rewrite_images(&mut ast, &figures.urls)?;
    let document = berlin_paper::import(
        &serde_json::to_string(&ast)?,
        &berlin_paper::Labels::parse(aux)?,
        bibliography,
        berlin_paper::Publication {
            id: source.id.clone(),
            metadata: Metadata {
                published: Some(source.published.clone()),
                ..Default::default()
            },
            provenance: Provenance {
                source: source.text.uri.clone(),
                source_format: SourceFormat::Latex,
                source_hash: digest(source.text.text.as_bytes()),
            },
            pdf_url: format!("{}/{}", url_prefix.trim_end_matches('/'), filename),
        },
    )?;
    let _ = berlin_document_html::Renderer::default().render(&document)?;
    Ok(document)
}

fn run(directory: &Path, program: &str, args: &[&str]) -> Result<String, Error> {
    crate::util::process::run(
        Command::new(program)
            .args(args)
            .current_dir(directory)
            .env("openin_any", "p")
            .env("openout_any", "p")
            .env("SOURCE_DATE_EPOCH", "315532800")
            .env("FORCE_SOURCE_DATE", "1"),
        crate::util::process::Limits::default(),
    )
    .with_context(|| format!("paper tool {program}; use the optional Nix papers shell"))
}

fn read_text(path: &Path) -> Result<String, Error> {
    if fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        bail!("input exceeds 16 MiB: {}", path.display());
    }
    fs::read_to_string(path).with_context(|| format!("unable to read {}", path.display()))
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "\\documentclass{article}\n\\usepackage{hyperref}\n\\title{Example}\n\\author{Author}\n\\date{2026-09-09}\n\\begin{document}\n\\section{Note}\\label{sec:note}\nText.\n\\end{document}";

    #[test]
    fn paper_compilation_binds_the_web_edition_to_the_pdf_and_resolved_bibliography() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("paper.tex"),
            include_str!("../../support/fixtures/papers/paper.tex"),
        )
        .unwrap();
        fs::write(
            root.path().join("references.bib"),
            include_str!("../../support/fixtures/papers/references.bib"),
        )
        .unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        let sources = load(&project, "*.tex").unwrap();
        let source = &sources[0];
        let pdf_bytes = b"%PDF-1.7\nSynthetic compiler output\n";
        let mut calls = Vec::new();
        let compiled = compile_one(source, "/papers", |work, program, args| {
            calls.push((program.to_owned(), args[0].to_owned()));
            let output = match (program, args[0]) {
                ("pdflatex", "-recorder") => {
                    assert!(args.contains(&"-no-shell-escape"));
                    fs::write(work.join("paper.aux"), include_str!("../../crates/bln-paper/tests/fixtures/paper.aux"))?;
                    fs::write(work.join("paper.log"), b"")?;
                    fs::write(work.join("paper.fls"), b"INPUT paper.tex\n")?;
                    fs::write(work.join("paper.pdf"), pdf_bytes)?;
                    ""
                }
                ("bibtex", "paper") => {
                    let [bibliography] = source.snapshot.resources.as_slice() else {
                        panic!("the paper should capture exactly one bibliography");
                    };
                    assert_eq!(
                        fs::read(work.join(&bibliography.relative))?,
                        include_bytes!("../../support/fixtures/papers/references.bib"),
                    );
                    fs::write(work.join("paper.bbl"), r"\begin{thebibliography}{1}\bibitem{example} Synthetic reference\end{thebibliography}")?;
                    ""
                }
                ("pandoc", "web.tex") => include_str!("../../crates/bln-paper/tests/fixtures/paper.json"),
                ("pandoc", "bibliography-item.tex") => include_str!("../../crates/bln-paper/tests/fixtures/reference.json"),
                _ => panic!("unexpected compiler command {program} {args:?}"),
            };
            Ok(output.into())
        }).unwrap();
        let order = calls
            .iter()
            .map(|(program, first_arg)| (program.as_str(), first_arg.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                ("pdflatex", "-recorder"),
                ("bibtex", "paper"),
                ("pdflatex", "-recorder"),
                ("pdflatex", "-recorder"),
                ("pandoc", "web.tex"),
                ("pandoc", "bibliography-item.tex"),
            ]
        );
        assert!(compiled.cacheable);
        let filename = format!("{}.pdf", digest(pdf_bytes));
        let artifact = Artifact {
            value: PaperResult {
                document: compiled.document,
                assets: compiled.assets,
            },
            bytes: compiled.pdf,
        };
        assert!(valid_cached_paper(&artifact, source));
        let document = materialize_paper(root.path(), artifact).unwrap();
        assert_eq!(fs::read(root.path().join(&filename)).unwrap(), pdf_bytes);
        let html = berlin_document_html::Renderer::default()
            .render(&document)
            .unwrap();
        assert!(html.as_str().contains(&format!("/papers/{filename}")));
        assert!(html.as_str().contains("href=\"#ref-example\""));
    }

    #[test]
    fn refuses_unstable_aux_before_starting_the_web_conversion() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("paper.tex"), SOURCE).unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        let sources = load(&project, "*.tex").unwrap();
        let mut passes = 0;
        let result = compile_one(&sources[0], "/papers", |work, program, _| {
            assert_eq!(program, "pdflatex");
            passes += 1;
            fs::write(work.join("paper.aux"), passes.to_string())?;
            Ok(String::new())
        });
        let Err(error) = result else {
            panic!("an unstable aux file cannot support a web edition");
        };
        assert_eq!(
            error.to_string(),
            "paper labels did not stabilize after compilation"
        );
        assert_eq!(passes, 3);
    }

    #[test]
    fn source_owned_metadata_overrides_iso_date_and_path_defaults() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("paper.tex");
        fs::write(&path, SOURCE).unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        let sources = load(&project, "*.tex").unwrap();
        assert_eq!(sources[0].id.0, "latex:/paper.tex");
        assert_eq!(sources[0].published.to_string(), "2026-09-09");
        fs::write(
            &path,
            format!("% berlin: {{\"id\":\"stable\",\"published\":\"2020-01-02\"}}\n{SOURCE}"),
        )
        .unwrap();
        let sources = load(&project, "*.tex").unwrap();
        assert_eq!(sources[0].id.0, "stable");
        assert_eq!(sources[0].published.to_string(), "2020-01-02");
        fs::write(root.path().join("duplicate.tex"), fs::read(&path).unwrap()).unwrap();
        assert!(load(&project, "*.tex").is_err());
    }

    #[test]
    fn invalid_or_missing_dates_are_not_inferred_and_metadata_typos_fail() {
        let root = tempfile::tempdir().unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        for source in [
            SOURCE.replace("2026-09-09", "September 9, 2026"),
            SOURCE.replace("\\date{2026-09-09}", ""),
            format!("% berlin: {{\"publised\":\"2020-01-02\"}}\n{SOURCE}"),
        ] {
            fs::write(root.path().join("paper.tex"), source).unwrap();
            assert!(load(&project, "*.tex").is_err());
        }
    }

    #[test]
    fn named_roots_supply_portable_identity_and_snapshot_external_sources() {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(data.path().join("paper.tex"), SOURCE).unwrap();
        fs::write(
            root.path().join("berlin.pipeline.rhai"),
            format!(
                "const SOURCE_ROOTS = #{{papers: {:?}}};",
                data.path().to_str().unwrap()
            ),
        )
        .unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        let sources = load(&project, "@papers/*.tex").unwrap();
        assert_eq!(sources[0].id.0, "latex:@papers/paper.tex");
        fs::write(data.path().join("paper.tex"), "changed").unwrap();
        assert_eq!(sources[0].text.text, SOURCE);
    }

    #[test]
    fn paper_keys_cover_source_bibliography_identity_options_and_tools() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("paper.tex"), SOURCE).unwrap();
        let project = Project::new(root.path().to_owned(), vec![]);
        let source = load(&project, "*.tex").unwrap().remove(0);
        let key = cache_key(&source, "/papers", "toolchain-v1").unwrap();
        assert_ne!(
            key,
            cache_key(&source, "/downloads", "toolchain-v1").unwrap()
        );
        assert_ne!(key, cache_key(&source, "/papers", "toolchain-v2").unwrap());
        let mut variants = Vec::new();
        let mut changed = source.clone();
        changed.text.text.push_str("\n% edit");
        variants.push(changed);
        let mut changed = source.clone();
        changed.id = ContentId("another".into());
        variants.push(changed);
        let mut changed = source.clone();
        changed.published = "2020-01-01".parse().unwrap();
        variants.push(changed);
        let mut changed = source.clone();
        changed.text.uri.push_str(".moved");
        variants.push(changed);
        let mut changed = source.clone();
        changed.snapshot.dependencies.push(source.text.clone());
        let bib_key = cache_key(&changed, "/papers", "toolchain-v1").unwrap();
        variants.push(changed.clone());
        changed.snapshot.dependencies[0].text.push_str("edited");
        assert_ne!(
            bib_key,
            cache_key(&changed, "/papers", "toolchain-v1").unwrap()
        );
        for changed in variants {
            assert_ne!(key, cache_key(&changed, "/papers", "toolchain-v1").unwrap());
        }
    }
}
