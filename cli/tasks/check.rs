//! Prepares only the document branch of one website output; no publishing effects.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Error, bail};
use berlin_content::AuthoringReport;
use berlin_core::{NodeId, Operation, PipelineLoader, PipelineNode, PipelinePlan};

use super::{ExecutionOptions, RuntimeArtifact, executor::NodeExecutor};
use crate::project::Project;

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Report {
    Authoring(AuthoringReport),
    Publication {
        kind: &'static str,
        schema_version: u8,
        publication: String,
        placements: usize,
        sources: usize,
        composition_fingerprint: String,
        diagnostics: Vec<super::receipt::Diagnostic>,
        authoring: Option<AuthoringReport>,
    },
}
impl Report {
    pub fn has_errors(&self) -> bool {
        match self {
            Self::Authoring(report) => report.has_errors(),
            Self::Publication { authoring, .. } => {
                authoring.as_ref().is_some_and(AuthoringReport::has_errors)
            }
        }
    }
}

pub(crate) fn inspect(project: &Project, pipeline: &str) -> Result<Report, Error> {
    let program = crate::pipeline::load_pipeline_program(project)?;
    let captured_project = project.with_captured_source_roots(program.source_roots());
    let project = &captured_project;
    let plan = program
        .load(pipeline)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    plan.validate()?;
    let required = document_branch(&plan, publication_documents(&plan)?)?;
    inspect_branch(project, &program, &plan, &required)
}

fn inspect_branch(
    project: &Project,
    program: &berlin_pipeline_dsl::RhaiPipelineLoader,
    plan: &PipelinePlan,
    required: &HashSet<NodeId>,
) -> Result<Report, Error> {
    let mut artifacts = HashMap::new();
    let mut diagnostics = Vec::new();
    let mut consumed_inputs = Vec::new();

    // The complete branch has been checked against a read-only allowlist before
    // executing any node. In particular, dry-run Org export is not a substitute
    // for the Markdown that would actually be published.
    for node in plan
        .topological_order()?
        .into_iter()
        .filter(|node| required.contains(&node.id))
    {
        let executor = NodeExecutor {
            consumed_inputs: &mut consumed_inputs,
            project,
            artifacts: &artifacts,
            program,
            options: ExecutionOptions {
                dry_run: true,
                ..ExecutionOptions::default()
            },
            output_root: project.root(),
            diagnostics: &mut diagnostics,
        };
        let Some(artifact) = inspect_node(executor, node)? else {
            continue;
        };
        artifacts.insert(node.id.clone(), artifact);
        if let Some(report) = catalog_errors(project, artifacts.get(&node.id))? {
            return Ok(Report::Authoring(report));
        }
    }
    let composed = artifacts
        .values()
        .find_map(|artifact| match artifact {
            RuntimeArtifact::Composed(composed) => Some(composed),
            _ => None,
        })
        .context("publication branch did not produce composed content")?;
    publication_report(project, composed, diagnostics)
}

fn inspect_node(
    mut executor: NodeExecutor<'_>,
    node: &PipelineNode,
) -> Result<Option<RuntimeArtifact>, Error> {
    let artifact = executor.execute(node)?;
    match &artifact {
        None if !matches!(
            node.operation,
            Operation::RenderHtml { .. } | Operation::RenderText { .. }
        ) =>
        {
            bail!("Document preparation did not produce an artifact");
        }
        Some(artifact) if artifact.has_empty_publication_input() => {
            bail!(
                "Markdown source node '{}' matched no files; export Org first if this pipeline reads generated Markdown",
                node.id
            );
        }
        _ => Ok(artifact),
    }
}

fn catalog_errors(
    project: &Project,
    artifact: Option<&RuntimeArtifact>,
) -> Result<Option<AuthoringReport>, Error> {
    let Some(RuntimeArtifact::Catalog(catalog)) = artifact else {
        return Ok(None);
    };
    let report = authoring_report(project, catalog)?;
    Ok(report.has_errors().then_some(report))
}

fn publication_report(
    project: &Project,
    composed: &berlin_publication::ComposedArtifact,
    diagnostics: Vec<super::receipt::Diagnostic>,
) -> Result<Report, Error> {
    let (publication, placements, sources, composition_fingerprint) = match composed {
        berlin_publication::ComposedArtifact::Single(assembly) => (
            assembly.spec().metadata.id.0.clone(),
            assembly.placements().len(),
            assembly.sources().len(),
            assembly.composition_fingerprint().to_owned(),
        ),
        berlin_publication::ComposedArtifact::Site(assembly) => (
            assembly.spec().id.0.clone(),
            assembly.routes().len(),
            assembly.catalog().len(),
            assembly.composition_fingerprint().to_owned(),
        ),
    };
    Ok(Report::Publication {
        kind: "publication",
        schema_version: 2,
        publication,
        placements,
        sources,
        composition_fingerprint,
        diagnostics,
        authoring: Some(authoring_report(project, composed.catalog())?),
    })
}

fn authoring_report(
    project: &Project,
    catalog: &berlin_publication::PublicationCatalog,
) -> Result<AuthoringReport, Error> {
    let mut report = AuthoringReport::analyze_documents(catalog.local_documents())?;
    report.excluded_drafts = catalog.excluded_drafts();
    super::origins::enrich_documents(project, catalog.local_documents(), &mut report);
    Ok(report)
}

fn publication_documents(plan: &PipelinePlan) -> Result<&NodeId, Error> {
    let outputs: Vec<_> = plan
        .nodes()
        .iter()
        .filter(|node| {
            matches!(
                node.operation,
                Operation::RenderHtml { .. } | Operation::RenderText { .. }
            )
        })
        .collect();
    let [website] = outputs.as_slice() else {
        bail!(
            "check requires exactly one publication output; found {}. Select a publication pipeline with --pipeline (export Org separately).",
            outputs.len()
        );
    };
    Ok(&website.id)
}

fn document_branch(plan: &PipelinePlan, root: &NodeId) -> Result<HashSet<NodeId>, Error> {
    let nodes: HashMap<_, _> = plan.nodes().iter().map(|node| (&node.id, node)).collect();
    let mut pending = vec![root];
    let mut required = HashSet::new();
    while let Some(id) = pending.pop() {
        if !required.insert(id.clone()) {
            continue;
        }
        let node = nodes
            .get(id)
            .context("Document preparation node is missing")?;
        match node.operation {
            Operation::LoadGit { .. }
            | Operation::LoadMarkdown { .. }
            | Operation::LoadAssets { .. }
            | Operation::LoadData { .. }
            | Operation::ParseDocuments
            | Operation::ParseResources { .. }
            | Operation::MergeDocuments
            | Operation::ParseMarkdown
            | Operation::MapDocuments { .. } => {}
            Operation::AssembleCatalog { .. }
            | Operation::Compose { .. }
            | Operation::RenderHtml { .. }
            | Operation::RenderText { .. } => {}
            _ => bail!(
                "check cannot execute document input '{}' ({:?}); it only reads Markdown/semantic documents, merges collections and applies mappings. Export Org or import papers explicitly first.",
                node.id,
                node.operation
            ),
        }
        pending.extend(&node.dependencies);
    }
    Ok(required)
}
