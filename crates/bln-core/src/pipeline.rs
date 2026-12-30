use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use crate::WebsiteConfig;
use serde::Deserialize;
use serde::Serialize;
use std::borrow::Cow;

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(String);

impl NodeId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl From<&str> for NodeId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for NodeId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FunctionRef(String);

impl FunctionRef {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A captured composition choice. Presets use the same execution and assembly
/// boundary as an optional user-defined function.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Composer {
    Function(FunctionRef),
    Standard(berlin_publication::StandardComposition),
}
impl From<FunctionRef> for Composer {
    fn from(value: FunctionRef) -> Self {
        Self::Function(value)
    }
}
impl Composer {
    pub fn name(&self) -> &str {
        match self {
            Self::Function(f) => f.as_str(),
            Self::Standard(s) => s.name(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    LatexSources,
    OrgSources,
    MarkdownSources,
    Documents,
    DataSources,
    ExternalResources,
    Repository,
    Catalog,
    Composed,
    CssSources,
    Stylesheets,
    StaticAssets,
    Website,
    PublicationText,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Operation {
    LoadLatex {
        pattern: String,
    },
    CompilePapers {
        url_prefix: String,
    },
    CompileDiagrams {
        engine: crate::TexEngine,
    },
    LoadOrg {
        pattern: String,
    },
    LoadMarkdown {
        pattern: String,
    },
    LoadGit {
        pattern: String,
        config: Box<berlin_git::Config>,
    },
    LoadData {
        pattern: String,
    },
    LoadCss {
        pattern: String,
    },
    LoadAssets {
        pattern: String,
    },
    ExportOrg {
        backend: String,
        section: String,
    },
    ParseMarkdown,
    ParseDocuments,
    MergeDocuments,
    ParseResources {
        namespace: String,
    },
    AssembleCatalog {
        parts: Vec<ArtifactKind>,
        options: Box<berlin_publication::PublicationOptions>,
    },
    Compose {
        composer: Composer,
    },
    RenderHtml {
        config: Box<WebsiteConfig>,
        #[serde(default)]
        asset_mounts: Vec<String>,
    },
    RenderText {
        config: berlin_publication::TextConfig,
    },
    MapDocuments {
        mapper: FunctionRef,
    },
    CompileCss,
    CopyAssets,
}

impl Operation {
    pub fn website_config(&self) -> Option<&WebsiteConfig> {
        match self {
            Self::RenderHtml { config, .. } => Some(config),
            _ => None,
        }
    }
    pub fn signature(&self) -> OperationSignature<'_> {
        self.describe().signature
    }

    /// The operation's data-flow contract and base label for a plan.
    pub fn describe(&self) -> OperationDescription<'_> {
        let (label, signature) = match self {
            Self::LoadLatex { .. }
            | Self::LoadOrg { .. }
            | Self::LoadMarkdown { .. }
            | Self::LoadGit { .. }
            | Self::LoadData { .. }
            | Self::LoadCss { .. }
            | Self::LoadAssets { .. } => self.source_descriptor(),
            Self::AssembleCatalog { .. }
            | Self::Compose { .. }
            | Self::ParseMarkdown
            | Self::ParseDocuments
            | Self::MergeDocuments
            | Self::ParseResources { .. }
            | Self::MapDocuments { .. } => self.transform_descriptor(),
            Self::RenderHtml { .. }
            | Self::RenderText { .. }
            | Self::CompileDiagrams { .. }
            | Self::CompilePapers { .. }
            | Self::ExportOrg { .. }
            | Self::CompileCss
            | Self::CopyAssets => self.writer_descriptor(),
        };
        OperationDescription { label, signature }
    }

    fn source_descriptor(&self) -> (&'static str, OperationSignature<'_>) {
        match self {
            Self::LoadLatex { .. } => (
                "load latex",
                OperationSignature::source(ArtifactKind::LatexSources),
            ),
            Self::LoadOrg { .. } => (
                "load org",
                OperationSignature::source(ArtifactKind::OrgSources),
            ),
            Self::LoadMarkdown { .. } => (
                "load markdown",
                OperationSignature::source(ArtifactKind::MarkdownSources),
            ),
            Self::LoadGit { .. } => (
                "load git",
                OperationSignature::source(ArtifactKind::Repository),
            ),
            Self::LoadData { .. } => (
                "load data",
                OperationSignature::source(ArtifactKind::DataSources),
            ),
            Self::LoadCss { .. } => (
                "load css",
                OperationSignature::source(ArtifactKind::CssSources),
            ),
            Self::LoadAssets { .. } => (
                "load assets",
                OperationSignature::source(ArtifactKind::StaticAssets),
            ),
            _ => unreachable!("descriptor dispatch requires a source operation"),
        }
    }

    fn transform_descriptor(&self) -> (&'static str, OperationSignature<'_>) {
        match self {
            Self::AssembleCatalog { parts, .. } => (
                "assemble resource catalog",
                OperationSignature::artifact(parts, ArtifactKind::Catalog),
            ),
            Self::Compose { .. } => (
                "compose",
                OperationSignature::artifact(&[ArtifactKind::Catalog], ArtifactKind::Composed),
            ),
            Self::ParseMarkdown => (
                "parse markdown",
                OperationSignature::artifact(
                    &[ArtifactKind::MarkdownSources],
                    ArtifactKind::Documents,
                ),
            ),
            Self::ParseDocuments => (
                "parse semantic documents",
                OperationSignature::artifact(&[ArtifactKind::DataSources], ArtifactKind::Documents),
            ),
            Self::MergeDocuments => (
                "merge documents",
                OperationSignature::artifact(
                    &[ArtifactKind::Documents, ArtifactKind::Documents],
                    ArtifactKind::Documents,
                ),
            ),
            Self::ParseResources { .. } => (
                "parse resources",
                OperationSignature::artifact(
                    &[ArtifactKind::DataSources],
                    ArtifactKind::ExternalResources,
                ),
            ),
            Self::MapDocuments { .. } => (
                "map documents",
                OperationSignature::artifact(&[ArtifactKind::Documents], ArtifactKind::Documents),
            ),
            _ => unreachable!("descriptor dispatch requires a transform operation"),
        }
    }

    fn writer_descriptor(&self) -> (&'static str, OperationSignature<'_>) {
        match self {
            Self::RenderHtml { asset_mounts, .. } => (
                "render HTML",
                OperationSignature {
                    inputs: Cow::Owned(
                        std::iter::once(ArtifactKind::Composed)
                            .chain(std::iter::repeat_n(
                                ArtifactKind::StaticAssets,
                                asset_mounts.len(),
                            ))
                            .collect(),
                    ),
                    output: ArtifactKind::Website,
                    produces_value: false,
                    writes_output: true,
                },
            ),
            Self::RenderText { .. } => (
                "render text",
                OperationSignature::output(
                    &[ArtifactKind::Composed],
                    ArtifactKind::PublicationText,
                ),
            ),
            Self::CompileDiagrams { .. } => (
                "compile diagrams",
                OperationSignature::artifact_and_output(
                    &[ArtifactKind::DataSources, ArtifactKind::StaticAssets],
                    ArtifactKind::StaticAssets,
                ),
            ),
            Self::CompilePapers { .. } => (
                "compile papers",
                OperationSignature::artifact_and_output(
                    &[ArtifactKind::LatexSources],
                    ArtifactKind::Documents,
                ),
            ),
            Self::ExportOrg { .. } => (
                "export org",
                OperationSignature::artifact_and_output(
                    &[ArtifactKind::OrgSources],
                    ArtifactKind::MarkdownSources,
                ),
            ),
            Self::CompileCss => (
                "compile css",
                OperationSignature::output(&[ArtifactKind::CssSources], ArtifactKind::Stylesheets),
            ),
            Self::CopyAssets => (
                "copy assets",
                OperationSignature::output(
                    &[ArtifactKind::StaticAssets],
                    ArtifactKind::StaticAssets,
                ),
            ),
            _ => unreachable!("descriptor dispatch requires a writer operation"),
        }
    }

    pub fn output_kind(&self) -> ArtifactKind {
        self.signature().output
    }

    pub fn source_pattern(&self) -> Option<&str> {
        match self {
            Self::LoadOrg { pattern }
            | Self::LoadLatex { pattern }
            | Self::LoadMarkdown { pattern }
            | Self::LoadGit { pattern, .. }
            | Self::LoadData { pattern }
            | Self::LoadCss { pattern }
            | Self::LoadAssets { pattern } => Some(pattern),
            _ => None,
        }
    }
}

pub struct OperationDescription<'a> {
    pub label: &'static str,
    pub signature: OperationSignature<'a>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationSignature<'a> {
    pub inputs: Cow<'a, [ArtifactKind]>,
    pub output: ArtifactKind,
    pub produces_value: bool,
    pub writes_output: bool,
}

impl<'a> OperationSignature<'a> {
    fn source(output: ArtifactKind) -> Self {
        Self::artifact(&[], output)
    }

    fn artifact(inputs: &'a [ArtifactKind], output: ArtifactKind) -> Self {
        Self {
            inputs: Cow::Borrowed(inputs),
            output,
            produces_value: true,
            writes_output: false,
        }
    }

    fn artifact_and_output(inputs: &'a [ArtifactKind], output: ArtifactKind) -> Self {
        Self {
            writes_output: true,
            ..Self::artifact(inputs, output)
        }
    }

    fn output(inputs: &'a [ArtifactKind], output: ArtifactKind) -> Self {
        Self {
            inputs: Cow::Borrowed(inputs),
            output,
            produces_value: false,
            writes_output: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PipelineNode {
    pub id: NodeId,
    pub operation: Operation,
    #[serde(default)]
    pub dependencies: Vec<NodeId>,
    pub output_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment: Option<crate::DeploymentTarget>,
}

impl PipelineNode {
    pub fn new(id: impl Into<NodeId>, operation: Operation) -> Self {
        Self {
            id: id.into(),
            operation,
            dependencies: Vec::new(),
            output_path: None,
            deployment: None,
        }
    }

    pub fn depends_on(mut self, id: impl Into<NodeId>) -> Self {
        self.dependencies.push(id.into());
        self
    }

    pub fn output_to(mut self, path: impl Into<PathBuf>) -> Self {
        self.output_path = Some(path.into());
        self
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PipelinePlan {
    nodes: Vec<PipelineNode>,
}

pub trait PipelineLoader {
    type Error: std::error::Error;

    fn load(&self, name: &str) -> Result<PipelinePlan, Self::Error>;
}

impl PipelinePlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_node(mut self, node: PipelineNode) -> Self {
        self.nodes.push(node);
        self
    }

    pub fn nodes(&self) -> &[PipelineNode] {
        &self.nodes
    }

    pub fn validate(&self) -> Result<(), PipelineValidationError> {
        let nodes_by_id = self.validate_nodes()?;
        self.validate_dependencies(&nodes_by_id)?;
        TopologicalTraversal::new(nodes_by_id).order(&self.nodes)?;
        Ok(())
    }

    fn validate_nodes(&self) -> Result<HashMap<NodeId, &PipelineNode>, PipelineValidationError> {
        if self.nodes.len() > 10_000 {
            return Err(PipelineValidationError::InvalidCatalog {
                node: NodeId::new("graph"),
                message: "graph node count exceeds 10000",
            });
        }
        let mut nodes_by_id = HashMap::with_capacity(self.nodes.len());
        let mut output_paths = HashMap::new();

        for node in &self.nodes {
            validate_node_bounds(node)?;
            if nodes_by_id.insert(node.id.clone(), node).is_some() {
                return Err(PipelineValidationError::DuplicateNode(node.id.clone()));
            }

            validate_node(node, &mut output_paths)?;
        }

        self.validate_output_ownership(&nodes_by_id)?;
        Ok(nodes_by_id)
    }

    fn validate_output_ownership(
        &self,
        nodes_by_id: &HashMap<NodeId, &PipelineNode>,
    ) -> Result<(), PipelineValidationError> {
        // A composed renderer owns its complete product directory.
        for node in self.nodes.iter().filter(|node| {
            matches!(
                node.operation,
                Operation::RenderHtml { .. } | Operation::RenderText { .. }
            )
        }) {
            self.validate_owned_output(node, nodes_by_id)?;
        }
        Ok(())
    }

    fn validate_owned_output(
        &self,
        node: &PipelineNode,
        nodes_by_id: &HashMap<NodeId, &PipelineNode>,
    ) -> Result<(), PipelineValidationError> {
        let Some(root) = &node.output_path else {
            return Ok(());
        };
        let ancestors = ancestor_ids(node, nodes_by_id);
        for other in self.nodes.iter().filter(|other| other.id != node.id) {
            let Some(path) = other
                .output_path
                .as_deref()
                .filter(|path| paths_overlap(path, root))
            else {
                continue;
            };
            let allowed = is_colocated_website_asset(node, other, root, path, &ancestors)
                && self.asset_has_one_writer(node, other, path);
            if !allowed {
                return Err(PipelineValidationError::PublicationOutputConflict {
                    first: node.id.clone(),
                    second: other.id.clone(),
                });
            }
        }
        Ok(())
    }

    fn asset_has_one_writer(&self, site: &PipelineNode, asset: &PipelineNode, path: &Path) -> bool {
        !self.nodes.iter().any(|candidate| {
            candidate.id != site.id
                && candidate.id != asset.id
                && candidate
                    .output_path
                    .as_deref()
                    .is_some_and(|other| paths_overlap(other, path))
        })
    }

    fn validate_dependencies(
        &self,
        nodes_by_id: &HashMap<NodeId, &PipelineNode>,
    ) -> Result<(), PipelineValidationError> {
        self.nodes
            .iter()
            .try_for_each(|node| validate_node_inputs(node, nodes_by_id))
    }

    /// Orders dependencies before their consumers.
    ///
    /// Rejects duplicate IDs, unknown dependencies, and cycles. Operation signatures
    /// and path constraints are checked separately by `validate`.
    pub fn topological_order(&self) -> Result<Vec<&PipelineNode>, PipelineValidationError> {
        let mut nodes_by_id = HashMap::with_capacity(self.nodes.len());
        for node in &self.nodes {
            if nodes_by_id.insert(node.id.clone(), node).is_some() {
                return Err(PipelineValidationError::DuplicateNode(node.id.clone()));
            }
        }

        TopologicalTraversal::new(nodes_by_id).order(&self.nodes)
    }
}

fn validate_node_bounds(node: &PipelineNode) -> Result<(), PipelineValidationError> {
    if node.id.as_str().is_empty()
        || node.id.as_str().len() > 256
        || node.id.as_str().chars().any(char::is_control)
    {
        return Err(PipelineValidationError::InvalidCatalog {
            node: NodeId::new("graph"),
            message: "invalid or oversized graph node identity",
        });
    }
    if node.dependencies.len() > 10_000 {
        return Err(PipelineValidationError::InvalidCatalog {
            node: node.id.clone(),
            message: "graph dependency count exceeds 10000",
        });
    }
    Ok(())
}

fn validate_node(
    node: &PipelineNode,
    outputs: &mut HashMap<PathBuf, NodeId>,
) -> Result<(), PipelineValidationError> {
    validate_operation_shape(node)?;
    validate_source_pattern(node)?;
    validate_paper_url(node)?;
    validate_output(node, outputs)?;
    validate_deployment(node)
}

fn validate_deployment(node: &PipelineNode) -> Result<(), PipelineValidationError> {
    if let Some(target) = &node.deployment {
        let validation = if node.operation.website_config().is_some() {
            target.validate()
        } else {
            Err("only website outputs support deployment")
        };
        validation.map_err(|message| PipelineValidationError::InvalidDeployment {
            node: node.id.clone(),
            message,
        })?;
    }
    Ok(())
}

fn ancestor_ids<'a>(
    node: &'a PipelineNode,
    nodes: &HashMap<NodeId, &'a PipelineNode>,
) -> HashSet<&'a NodeId> {
    let mut ancestors = HashSet::new();
    let mut pending = node.dependencies.iter().collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if ancestors.insert(id)
            && let Some(parent) = nodes.get(id)
        {
            pending.extend(parent.dependencies.iter());
        }
    }
    ancestors
}

fn paths_overlap(first: &Path, second: &Path) -> bool {
    first.starts_with(second) || second.starts_with(first)
}

fn is_colocated_website_asset(
    site: &PipelineNode,
    asset: &PipelineNode,
    root: &Path,
    path: &Path,
    ancestors: &HashSet<&NodeId>,
) -> bool {
    site.operation.website_config().is_some()
        && ancestors.contains(&asset.id)
        && path != root
        && path.starts_with(root)
        && matches!(
            asset.operation,
            Operation::CompilePapers { .. } | Operation::CompileDiagrams { .. }
        )
}

fn validate_source_pattern(node: &PipelineNode) -> Result<(), PipelineValidationError> {
    if let Some(pattern) = node.operation.source_pattern() {
        let path = Path::new(pattern);
        if pattern.len() > 4096 || !is_confined_relative_path(path) {
            return Err(PipelineValidationError::UnsafeSourcePattern {
                node: node.id.clone(),
                pattern: pattern.into(),
            });
        }
    }
    Ok(())
}

fn validate_paper_url(node: &PipelineNode) -> Result<(), PipelineValidationError> {
    if let Operation::CompilePapers { url_prefix } = &node.operation {
        let valid = url_prefix.strip_prefix('/').is_some_and(|path| {
            !path.is_empty()
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && part != "."
                        && part != ".."
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                })
        });
        if !valid {
            return Err(PipelineValidationError::InvalidPaperUrl {
                node: node.id.clone(),
                prefix: url_prefix.clone(),
            });
        }
    }
    Ok(())
}

fn validate_output(
    node: &PipelineNode,
    output_paths: &mut HashMap<PathBuf, NodeId>,
) -> Result<(), PipelineValidationError> {
    let writes_output = node.operation.signature().writes_output;
    match (&node.output_path, writes_output) {
        (Some(path), _) => {
            validate_output_path(node, path, output_paths)?;
            if !writes_output {
                return Err(PipelineValidationError::UnexpectedOutputPath(
                    node.id.clone(),
                ));
            }
        }
        (None, true) => {
            return Err(PipelineValidationError::MissingOutputPath(node.id.clone()));
        }
        (None, false) => {}
    }
    Ok(())
}

fn validate_output_path(
    node: &PipelineNode,
    path: &Path,
    output_paths: &mut HashMap<PathBuf, NodeId>,
) -> Result<(), PipelineValidationError> {
    if !is_confined_relative_path(path) {
        return Err(PipelineValidationError::UnsafeOutputPath {
            node: node.id.clone(),
            path: path.to_owned(),
        });
    }
    if let Some(first) = output_paths.insert(path.to_owned(), node.id.clone()) {
        return Err(PipelineValidationError::DuplicateOutput {
            path: path.to_owned(),
            first,
            second: node.id.clone(),
        });
    }
    Ok(())
}

// Validate variable arity before signature() can allocate its input vector.
fn validate_operation_shape(node: &PipelineNode) -> Result<(), PipelineValidationError> {
    let result = match &node.operation {
        Operation::LoadGit { config, .. } => {
            berlin_git::validate(config).map_err(|_| "invalid Git repository configuration")
        }
        Operation::RenderHtml { asset_mounts, .. } => validate_asset_mounts(asset_mounts),
        Operation::AssembleCatalog { parts, options } => {
            validate_catalog_shape(parts, options, &node.dependencies)
        }
        _ => Ok(()),
    };
    result.map_err(|message| PipelineValidationError::InvalidCatalog {
        node: node.id.clone(),
        message,
    })
}

fn validate_asset_mounts(asset_mounts: &[String]) -> Result<(), &'static str> {
    if asset_mounts.len() > 64 {
        return Err("HTML asset mount count exceeds 64");
    }
    let mut mounts: Vec<&Path> = Vec::new();
    for mount in asset_mounts {
        let path = Path::new(mount);
        if mount.len() > 1024
            || !is_confined_relative_path(path)
            || mounts.iter().any(|other| paths_overlap(path, other))
        {
            return Err("HTML asset mounts must be confined, nonoverlapping relative paths");
        }
        mounts.push(path);
    }
    Ok(())
}

fn validate_catalog_shape(
    parts: &[ArtifactKind],
    options: &berlin_publication::PublicationOptions,
    dependencies: &[NodeId],
) -> Result<(), &'static str> {
    if parts.is_empty()
        || parts.len() > 64
        || parts.iter().any(|kind| {
            !matches!(
                kind,
                ArtifactKind::Documents
                    | ArtifactKind::ExternalResources
                    | ArtifactKind::Repository
            )
        })
    {
        return Err("catalog requires 1..64 typed document/resource parts");
    }
    if options.limits.validate().is_err() || options.resource_limits.validate().is_err() {
        return Err("invalid catalog resource limits");
    }
    let mut seen = HashSet::new();
    if dependencies.iter().any(|id| !seen.insert(id)) {
        return Err("catalog has a duplicate dependency");
    }
    Ok(())
}

fn validate_node_inputs(
    node: &PipelineNode,
    nodes_by_id: &HashMap<NodeId, &PipelineNode>,
) -> Result<(), PipelineValidationError> {
    let signature = node.operation.signature();
    if !signature.inputs.is_empty() && node.dependencies.is_empty() {
        return Err(PipelineValidationError::MissingInput(node.id.clone()));
    }

    let input_kinds = node
        .dependencies
        .iter()
        .map(|dependency| dependency_output_kind(node, dependency, nodes_by_id))
        .collect::<Result<Vec<_>, _>>()?;

    if input_kinds.as_slice() != signature.inputs.as_ref() {
        return Err(PipelineValidationError::InvalidInputs {
            node: node.id.clone(),
            expected: signature.inputs.to_vec(),
            actual: input_kinds,
        });
    }
    Ok(())
}

fn dependency_output_kind(
    node: &PipelineNode,
    dependency: &NodeId,
    nodes_by_id: &HashMap<NodeId, &PipelineNode>,
) -> Result<ArtifactKind, PipelineValidationError> {
    let Some(input_node) = nodes_by_id.get(dependency) else {
        return Err(PipelineValidationError::UnknownDependency {
            node: node.id.clone(),
            dependency: dependency.clone(),
        });
    };
    let signature = input_node.operation.signature();
    if !signature.produces_value {
        return Err(PipelineValidationError::UnavailableRuntimeOutput {
            node: node.id.clone(),
            dependency: dependency.clone(),
        });
    }
    Ok(signature.output)
}

fn is_confined_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// State for one dependency-first depth-first traversal.
struct TopologicalTraversal<'a> {
    nodes_by_id: HashMap<NodeId, &'a PipelineNode>,
    visiting: HashSet<NodeId>,
    visited: HashSet<NodeId>,
    ordered: Vec<&'a PipelineNode>,
}

impl<'a> TopologicalTraversal<'a> {
    fn new(nodes_by_id: HashMap<NodeId, &'a PipelineNode>) -> Self {
        let ordered = Vec::with_capacity(nodes_by_id.len());
        Self {
            nodes_by_id,
            visiting: HashSet::new(),
            visited: HashSet::new(),
            ordered,
        }
    }

    fn order(
        mut self,
        nodes: &'a [PipelineNode],
    ) -> Result<Vec<&'a PipelineNode>, PipelineValidationError> {
        for node in nodes {
            self.visit(node)?;
        }
        Ok(self.ordered)
    }

    fn visit(&mut self, node: &'a PipelineNode) -> Result<(), PipelineValidationError> {
        if self.visited.contains(&node.id) {
            return Ok(());
        }
        if !self.visiting.insert(node.id.clone()) {
            return Err(PipelineValidationError::Cycle(node.id.clone()));
        }

        for dependency in &node.dependencies {
            let Some(&dependency_node) = self.nodes_by_id.get(dependency) else {
                return Err(PipelineValidationError::UnknownDependency {
                    node: node.id.clone(),
                    dependency: dependency.clone(),
                });
            };
            self.visit(dependency_node)?;
        }

        self.visiting.remove(&node.id);
        self.visited.insert(node.id.clone());
        self.ordered.push(node);
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum PipelineValidationError {
    #[error("pipeline catalog '{node}': {message}")]
    InvalidCatalog { node: NodeId, message: &'static str },
    #[error(
        "OutputConflict: composed output '{first}' overlaps another writer '{second}'; use a separate output root/pipeline"
    )]
    PublicationOutputConflict { first: NodeId, second: NodeId },
    #[error(
        "pipeline paper node '{node}' requires a confined root-relative PDF URL prefix, got '{prefix}'"
    )]
    InvalidPaperUrl { node: NodeId, prefix: String },
    #[error("pipeline deployment '{node}': {message}")]
    InvalidDeployment { node: NodeId, message: &'static str },
    #[error("pipeline node '{0}' is defined twice")]
    DuplicateNode(NodeId),
    #[error("pipeline nodes '{first}' and '{second}' both write '{}'", .path.display())]
    DuplicateOutput {
        path: PathBuf,
        first: NodeId,
        second: NodeId,
    },
    #[error("pipeline source '{node}' must stay within the project root: '{pattern}'")]
    UnsafeSourcePattern { node: NodeId, pattern: String },
    #[error("pipeline output '{node}' must stay within the project root: '{}'", .path.display())]
    UnsafeOutputPath { node: NodeId, path: PathBuf },
    #[error("pipeline node '{0}' must declare an output path")]
    MissingOutputPath(NodeId),
    #[error("pipeline node '{0}' cannot declare an output path")]
    UnexpectedOutputPath(NodeId),
    #[error("pipeline node '{0}' requires input")]
    MissingInput(NodeId),
    #[error("pipeline node '{node}' depends on unknown node '{dependency}'")]
    UnknownDependency { node: NodeId, dependency: NodeId },
    #[error("pipeline node '{node}' depends on effect-only node '{dependency}'")]
    UnavailableRuntimeOutput { node: NodeId, dependency: NodeId },
    #[error("pipeline node '{node}' requires inputs {expected:?}, got {actual:?}")]
    InvalidInputs {
        node: NodeId,
        expected: Vec<ArtifactKind>,
        actual: Vec<ArtifactKind>,
    },
    #[error("pipeline contains a cycle at node '{0}'")]
    Cycle(NodeId),
}

#[cfg(test)]
#[path = "pipeline/unified_tests.rs"]
mod unified_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn org_site_plan() -> PipelinePlan {
        PipelinePlan::new()
            .with_node(PipelineNode::new(
                "org_sources",
                Operation::LoadOrg {
                    pattern: "content/**/*.org".into(),
                },
            ))
            .with_node(
                PipelineNode::new(
                    "markdown",
                    Operation::ExportOrg {
                        backend: "hugo".into(),
                        section: "notes".into(),
                    },
                )
                .depends_on("org_sources")
                .output_to("content/notes"),
            )
            .with_node(
                PipelineNode::new("documents", Operation::ParseMarkdown).depends_on("markdown"),
            )
            .with_node(PipelineNode::new(
                "feed_data",
                Operation::LoadData {
                    pattern: "data/feed.csv".into(),
                },
            ))
            .with_node(
                PipelineNode::new(
                    "feed",
                    Operation::ParseResources {
                        namespace: "reading".into(),
                    },
                )
                .depends_on("feed_data"),
            )
            .with_node(
                PipelineNode::new(
                    "website_assembly",
                    Operation::AssembleCatalog {
                        parts: vec![ArtifactKind::Documents, ArtifactKind::ExternalResources],
                        options: Box::default(),
                    },
                )
                .depends_on("documents")
                .depends_on("feed"),
            )
            .with_node(
                PipelineNode::new(
                    "composed",
                    Operation::Compose {
                        composer: FunctionRef::new("notebook").into(),
                    },
                )
                .depends_on("website_assembly"),
            )
            .with_node(
                PipelineNode::new(
                    "website",
                    Operation::RenderHtml {
                        config: Box::default(),
                        asset_mounts: vec![],
                    },
                )
                .depends_on("composed")
                .output_to("_site"),
            )
    }

    #[test]
    fn validates_org_to_website_pipeline() {
        let plan = org_site_plan();

        assert_eq!(plan.validate(), Ok(()));
        assert_eq!(
            plan.topological_order()
                .unwrap()
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "org_sources",
                "markdown",
                "documents",
                "feed_data",
                "feed",
                "website_assembly",
                "composed",
                "website"
            ]
        );
    }

    #[test]
    fn topological_order_rejects_duplicate_ids_without_full_validation() {
        let plan = PipelinePlan::new()
            .with_node(PipelineNode::new("duplicate", Operation::ParseMarkdown))
            .with_node(PipelineNode::new("duplicate", Operation::ParseMarkdown));
        assert_eq!(
            plan.topological_order(),
            Err(PipelineValidationError::DuplicateNode("duplicate".into()))
        );
    }

    #[test]
    fn topological_order_handles_forward_and_shared_dependencies() {
        let plan = PipelinePlan::new()
            .with_node(PipelineNode::new("left", Operation::ParseMarkdown).depends_on("shared"))
            .with_node(PipelineNode::new("right", Operation::ParseMarkdown).depends_on("shared"))
            .with_node(PipelineNode::new("shared", Operation::ParseMarkdown));
        let ids: Vec<_> = plan
            .topological_order()
            .unwrap()
            .iter()
            .map(|node| node.id.clone())
            .collect();
        assert_eq!(
            ids,
            vec![
                NodeId::from("shared"),
                NodeId::from("left"),
                NodeId::from("right")
            ]
        );
    }

    #[test]
    fn rejects_unknown_dependency() {
        let plan = PipelinePlan::new().with_node(
            PipelineNode::new("documents", Operation::ParseMarkdown).depends_on("missing"),
        );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::UnknownDependency { .. })
        ));
    }

    #[test]
    fn rejects_artifact_type_mismatch() {
        let plan = PipelinePlan::new()
            .with_node(PipelineNode::new(
                "assets",
                Operation::LoadAssets {
                    pattern: "static/**/*".into(),
                },
            ))
            .with_node(
                PipelineNode::new("documents", Operation::ParseMarkdown).depends_on("assets"),
            );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::InvalidInputs { .. })
        ));
    }

    #[test]
    fn rejects_incomplete_website_assembly() {
        let plan = PipelinePlan::new()
            .with_node(PipelineNode::new(
                "markdown",
                Operation::LoadMarkdown {
                    pattern: "content/*.md".into(),
                },
            ))
            .with_node(
                PipelineNode::new("documents", Operation::ParseMarkdown).depends_on("markdown"),
            )
            .with_node(
                PipelineNode::new(
                    "website_assembly",
                    Operation::AssembleCatalog {
                        parts: vec![ArtifactKind::Documents, ArtifactKind::ExternalResources],
                        options: Box::default(),
                    },
                )
                .depends_on("documents"),
            );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::InvalidInputs { .. })
        ));
    }

    #[test]
    fn rejects_dependencies_on_effect_only_operations() {
        let plan = PipelinePlan::new()
            .with_node(PipelineNode::new(
                "css_sources",
                Operation::LoadCss {
                    pattern: "css/main.css".into(),
                },
            ))
            .with_node(
                PipelineNode::new("styles", Operation::CompileCss)
                    .depends_on("css_sources")
                    .output_to("_site/main.css"),
            )
            .with_node(
                PipelineNode::new("invalid", Operation::CompileCss)
                    .depends_on("styles")
                    .output_to("_site/other.css"),
            );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::UnavailableRuntimeOutput { .. })
        ));
    }

    #[test]
    fn rejects_cycles() {
        let plan = PipelinePlan::new()
            .with_node(
                PipelineNode::new(
                    "first",
                    Operation::MapDocuments {
                        mapper: FunctionRef::new("identity"),
                    },
                )
                .depends_on("second"),
            )
            .with_node(
                PipelineNode::new(
                    "second",
                    Operation::MapDocuments {
                        mapper: FunctionRef::new("identity"),
                    },
                )
                .depends_on("first"),
            );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::Cycle(_))
        ));
    }

    #[test]
    fn rejects_duplicate_output_paths() {
        let plan = org_site_plan().with_node(
            PipelineNode::new(
                "other_website",
                Operation::RenderHtml {
                    config: Box::default(),
                    asset_mounts: vec![],
                },
            )
            .depends_on("composed")
            .output_to("_site"),
        );

        assert!(matches!(
            plan.validate(),
            Err(PipelineValidationError::DuplicateOutput { .. })
        ));
    }

    #[test]
    fn rejects_paths_outside_the_project_capability() {
        let unsafe_source = PipelinePlan::new().with_node(PipelineNode::new(
            "documents",
            Operation::LoadMarkdown {
                pattern: "../private/*.md".into(),
            },
        ));
        assert!(matches!(
            unsafe_source.validate(),
            Err(PipelineValidationError::UnsafeSourcePattern { .. })
        ));

        let unsafe_output = PipelinePlan::new().with_node(
            PipelineNode::new(
                "assets",
                Operation::LoadAssets {
                    pattern: "static/**/*".into(),
                },
            )
            .output_to("/tmp/public"),
        );
        assert!(matches!(
            unsafe_output.validate(),
            Err(PipelineValidationError::UnsafeOutputPath { .. })
        ));
    }
}
