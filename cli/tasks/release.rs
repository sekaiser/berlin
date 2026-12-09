//! Sealed website bundles. No credentials, network calls, or source rewrites.
pub(crate) mod announcements;
pub(crate) mod diff;
pub(crate) mod documents;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Error, bail};
use berlin_core::{DeploymentTarget, NodeId, PipelineLoader as _, PipelineNode, PipelinePlan};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::project::Project;
use documents::DocumentInventory;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub schema_version: u8,
    pub berlin_version: String,
    pub pipeline: String,
    pub website_node: String,
    pub url: Url,
    pub destination: DeploymentTarget,
    pub files: Vec<ReleaseFile>,
    // Omission preserves the canonical serialization and IDs of schema-1 releases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documents: Option<DocumentInventory>,
    /// Private captured public editions; never part of the uploaded site tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub articles: Option<ReleaseFile>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Obtained only by sealing or verifying a complete bundle. Reverify before use.
pub(crate) struct WebsiteRelease {
    pub id: String,
    pub manifest: Manifest,
    pub directory: PathBuf,
}

impl WebsiteRelease {
    pub fn site(&self) -> PathBuf {
        self.directory.join("site")
    }
}

pub(super) fn seal(
    project: &Project,
    pipeline: &str,
    plan: &PipelinePlan,
    staging: &Path,
    artifacts: &HashMap<NodeId, super::RuntimeArtifact>,
) -> Result<WebsiteRelease, Error> {
    let node = website_output(plan)?;
    let source = staging.join(
        node.output_path
            .as_ref()
            .context("website has no output directory")?,
    );
    let composed = super::executor::runtime_input(node, artifacts, 0, |artifact| match artifact {
        super::RuntimeArtifact::Composed(composed) => Some(composed),
        _ => None,
    })?;
    let content = ReleaseContent::capture(composed, node, &source)?;
    seal_output(project, pipeline, node, &source, content)
}

/// Import externally prepared bytes. The selected pipeline declares identity and
/// destination only: none of its build operations execute.
pub(crate) fn from_directory(
    project: &Project,
    pipeline: &str,
    directory: &Path,
) -> Result<WebsiteRelease, Error> {
    let _lock = super::output::ProjectLock::acquire(project.root())?;
    let program = crate::pipeline::load_pipeline_program(project)?;
    let plan = program
        .load(pipeline)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    plan.validate()?;
    let node = website_output(&plan)?;
    let source = project.root().join(directory);
    ensure_directory(&source)?;
    let source = source.canonicalize()?;
    // Imported bytes have no verified relationship to the current authoring inputs.
    seal_output(
        project,
        pipeline,
        node,
        &source,
        ReleaseContent::PreparedDirectory,
    )
}

pub(super) fn website_output(plan: &PipelinePlan) -> Result<&PipelineNode, Error> {
    let websites = plan
        .nodes()
        .iter()
        .filter(|node| node.operation.website_config().is_some())
        .collect::<Vec<_>>();
    let [node] = websites.as_slice() else {
        bail!("release requires exactly one website renderer");
    };
    let output = node
        .output_path
        .as_ref()
        .context("website has no output directory")?;
    // Do not silently omit another declared output from a website release.
    for path in plan
        .nodes()
        .iter()
        .filter_map(|node| node.output_path.as_ref())
    {
        if !path.starts_with(output) {
            bail!("release output '{}' is outside the website", path.display());
        }
    }
    Ok(node)
}

enum ReleaseContent<'a> {
    PreparedDirectory,
    Single(&'a berlin_publication::PublicationLimits),
    Site {
        documents: DocumentInventory,
        articles: Vec<u8>,
        limits: &'a berlin_publication::PublicationLimits,
    },
}

impl<'a> ReleaseContent<'a> {
    fn capture(
        composed: &'a berlin_publication::ComposedArtifact,
        node: &PipelineNode,
        source: &Path,
    ) -> Result<Self, Error> {
        let limits = composed.catalog().limits();
        let berlin_publication::ComposedArtifact::Site(site) = composed else {
            return Ok(Self::Single(limits));
        };
        let documents = DocumentInventory::from_site(site)?;
        let url = node
            .operation
            .website_config()
            .and_then(|config| config.url.as_ref())
            .context("missing website URL")?;
        let articles = super::announcement::packages::capture(site, url, source)?;
        Ok(Self::Site {
            documents,
            articles,
            limits,
        })
    }

    fn limits(&self) -> Option<&berlin_publication::PublicationLimits> {
        match self {
            Self::PreparedDirectory => None,
            Self::Single(limits) | Self::Site { limits, .. } => Some(limits),
        }
    }

    fn attach(self, temporary: &Path, manifest: &mut Manifest) -> Result<(), Error> {
        if let Self::Site {
            documents,
            articles,
            ..
        } = self
        {
            manifest.articles = Some(write_articles(temporary, &articles)?);
            manifest.documents = Some(documents);
            manifest.schema_version = 3;
        }
        Ok(())
    }
}

fn seal_output(
    project: &Project,
    pipeline: &str,
    node: &PipelineNode,
    source: &Path,
    content: ReleaseContent<'_>,
) -> Result<WebsiteRelease, Error> {
    let mut manifest = manifest_identity(pipeline, node)?;
    let source_files = inventory(source)?;
    let releases = prepare_release_directory(project.root(), source)?;
    let temporary = tempfile::Builder::new()
        .prefix(".preparing-")
        .tempdir_in(&releases)?;
    let site = temporary.path().join("site");
    manifest.files = stage_site(source, &site, &source_files, &manifest, content.limits())?;
    content.attach(temporary.path(), &mut manifest)?;
    install_release(project, &releases, &temporary, &manifest)
}

fn manifest_identity(pipeline: &str, node: &PipelineNode) -> Result<Manifest, Error> {
    let config = node
        .operation
        .website_config()
        .context("website renderer requires configuration")?;
    let url = config
        .url
        .clone()
        .context("release requires a website URL")?;
    validate_url(&url)?;
    let destination = node
        .deployment
        .clone()
        .context("website needs .deploy_to(github_pages(\"owner/repository\"))")?;
    destination.validate().map_err(Error::msg)?;
    Ok(Manifest {
        schema_version: 1,
        berlin_version: crate::version::berlin().to_string(),
        pipeline: pipeline.into(),
        website_node: node.id.as_str().into(),
        url,
        destination,
        files: Vec::new(),
        documents: None,
        articles: None,
    })
}

fn prepare_release_directory(root: &Path, source: &Path) -> Result<PathBuf, Error> {
    // Check before creating state so even an invalid source remains untouched.
    if root
        .canonicalize()?
        .join(".berlin/releases")
        .starts_with(source.canonicalize()?)
    {
        bail!("prepared website directory must not contain release state");
    }
    state_directory(root, "releases")
}

fn stage_site(
    source: &Path,
    site: &Path,
    files: &[ReleaseFile],
    manifest: &Manifest,
    publication_limits: Option<&berlin_publication::PublicationLimits>,
) -> Result<Vec<ReleaseFile>, Error> {
    // Add support files only to our private copy.
    copy_site(source, site, files)?;
    add_file(site, ".nojekyll", b"")?;
    add_pages_domain(site, &manifest.destination, &manifest.url)?;
    add_notices(site)?;
    if let Some(limits) = publication_limits {
        finalize_publication_manifest(site, limits)?;
    }
    let files = inventory(site)?;
    validate_site(site, &files)?;
    Ok(files)
}

fn add_pages_domain(site: &Path, destination: &DeploymentTarget, url: &Url) -> Result<(), Error> {
    let DeploymentTarget::GitHubPages { repository } = destination;
    let owner = repository.split('/').next().expect("validated repository");
    let default_host = format!("{}.github.io", owner.to_lowercase());
    let host = url.host_str().expect("validated URL");
    if host != default_host {
        add_file(site, "CNAME", format!("{host}\n").as_bytes())?;
    } else if site.join("CNAME").try_exists()? {
        bail!("default github.io release must not contain a custom-domain CNAME");
    }
    Ok(())
}

fn finalize_publication_manifest(
    site: &Path,
    limits: &berlin_publication::PublicationLimits,
) -> Result<(), Error> {
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(site.join("publication.json"))?)?;
    let production = manifest
        .get("output")
        .and_then(|output| output.get("processing"))
        .and_then(serde_json::Value::as_str)
        == Some("berlin-production/v1");
    super::composed::finalize_manifest(site, false, production, limits)
}

fn write_articles(directory: &Path, bytes: &[u8]) -> Result<ReleaseFile, Error> {
    let file = ReleaseFile {
        path: "articles.json".into(),
        bytes: bytes.len() as u64,
        sha256: digest(bytes),
    };
    write_synced_file(&directory.join(&file.path), bytes)?;
    Ok(file)
}

fn install_release(
    project: &Project,
    releases: &Path,
    temporary: &tempfile::TempDir,
    manifest: &Manifest,
) -> Result<WebsiteRelease, Error> {
    validate_document_inventory(manifest)?;
    let id = digest(&serde_json::to_vec(manifest)?);
    let directory = releases.join(&id);
    if !directory.try_exists()? {
        persist_release(temporary, &directory, releases, manifest)?;
    }
    register(project, open(project, &id)?)
}

fn persist_release(
    temporary: &tempfile::TempDir,
    directory: &Path,
    releases: &Path,
    manifest: &Manifest,
) -> Result<(), Error> {
    sync_tree(&temporary.path().join("site"))?;
    atomic_json(&temporary.path().join("manifest.json"), manifest)?;
    fs::rename(temporary.path(), directory)?;
    sync_directory(releases)
}

fn register(project: &Project, release: WebsiteRelease) -> Result<WebsiteRelease, Error> {
    if super::state::active(project.root())? {
        super::state::Store::open(project.root())?.record_release(&release)
            .context("bundle is sealed but could not be indexed; retry the release or run 'bln state index-releases'")?;
    }
    Ok(release)
}

pub(super) fn add_notices(site: &Path) -> Result<(), Error> {
    for (name, bytes) in [
        ("LICENSE.txt", include_bytes!("../../LICENSE").as_slice()),
        ("NOTICE.txt", include_bytes!("../../NOTICE").as_slice()),
        (
            "THIRD_PARTY_NOTICES.txt",
            include_bytes!("../THIRD_PARTY_NOTICES.txt").as_slice(),
        ),
    ] {
        add_file(site, &format!("licenses/berlin/{name}"), bytes)?;
    }
    Ok(())
}

pub(crate) fn open(project: &Project, id: &str) -> Result<WebsiteRelease, Error> {
    validate_id(id)?;
    let releases = project.root().join(".berlin/releases");
    ensure_directory(&project.root().join(".berlin"))?;
    ensure_directory(&releases)?;
    let directory = releases.join(id);
    ensure_directory(&directory)?;
    let manifest = read_manifest(&directory, id)?;
    verify_bundle(&directory, &manifest)?;
    Ok(WebsiteRelease {
        id: id.into(),
        manifest,
        directory,
    })
}

fn read_manifest(directory: &Path, id: &str) -> Result<Manifest, Error> {
    let path = directory.join("manifest.json");
    ensure_file(&path)?;
    let manifest = serde_json::from_slice(&fs::read(path)?)?;
    validate_manifest(&manifest, id)?;
    Ok(manifest)
}

fn verify_bundle(directory: &Path, manifest: &Manifest) -> Result<(), Error> {
    let site = directory.join("site");
    let files = inventory(&site)?;
    if files != manifest.files {
        bail!("release files changed; refusing to publish unreviewed bytes");
    }
    validate_site(&site, &files)?;
    if let Some(file) = &manifest.articles {
        read_verified_file(directory, file, super::announcement::packages::LIMIT)?;
    }
    Ok(())
}

/// Verify the bytes actually consumed, including when a previously opened bundle
/// is read again. A metadata check alone cannot bind a later filesystem read.
pub(crate) fn read_verified_file(
    root: &Path,
    file: &ReleaseFile,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    if file.bytes > limit as u64 {
        bail!("sealed file exceeds its size limit");
    }
    let path = root.join(&file.path);
    ensure_file(&path)?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(file.bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != file.bytes || digest(&bytes) != file.sha256 {
        bail!("sealed file bytes changed: {}", file.path);
    }
    Ok(bytes)
}

pub(super) fn validate_manifest(manifest: &Manifest, id: &str) -> Result<(), Error> {
    validate_id(id)?;
    validate_document_inventory(manifest)?;
    if digest(&serde_json::to_vec(manifest)?) != id {
        bail!("release manifest does not match its ID");
    }
    validate_url(&manifest.url)?;
    manifest.destination.validate().map_err(Error::msg)?;
    Ok(())
}

fn validate_document_inventory(manifest: &Manifest) -> Result<(), Error> {
    match (
        manifest.schema_version,
        &manifest.documents,
        &manifest.articles,
    ) {
        (1, None, None) => Ok(()),
        (2, Some(documents), None) => documents.validate(&manifest.files),
        (3, Some(documents), Some(file))
            if file.path == "articles.json"
                && file.bytes <= super::announcement::packages::LIMIT as u64 =>
        {
            validate_id(&file.sha256)?;
            documents.validate(&manifest.files)
        }
        _ => bail!("unsupported release schema or missing document inventory"),
    }
}

pub(crate) fn validate_id(id: &str) -> Result<(), Error> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        bail!("release ID must be a lowercase SHA-256 digest");
    }
    Ok(())
}

pub(super) fn validate_url(url: &Url) -> Result<(), Error> {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_some()
        || !matches!(url.host(), Some(url::Host::Domain(host)) if host != "localhost" && !host.ends_with(".localhost"))
    {
        bail!(
            "release requires a public HTTPS website URL without credentials, port, query, or fragment"
        );
    }
    Ok(())
}

fn validate_site(root: &Path, files: &[ReleaseFile]) -> Result<(), Error> {
    if !files
        .iter()
        .any(|file| file.path == "index.html" && file.bytes > 0)
    {
        bail!("release needs a nonempty index.html");
    }
    if !files.iter().any(|file| file.path == ".nojekyll") {
        bail!("Pages release needs .nojekyll");
    }
    for file in files.iter().filter(|file| file.path.ends_with(".html")) {
        let text = fs::read_to_string(root.join(&file.path))?;
        // This is a preview-leak guard, not an HTML/link validator or secret scanner.
        for marker in [
            "href=\"http://localhost:",
            "src=\"http://localhost:",
            "href=\"http://127.0.0.1:",
            "src=\"http://127.0.0.1:",
            "src=\"/__berlin/",
            "src=\"/static/js/live.js",
        ] {
            if text.contains(marker) {
                bail!("preview-only reference in {}: {marker}", file.path);
            }
        }
    }
    Ok(())
}

pub(crate) fn inventory(root: &Path) -> Result<Vec<ReleaseFile>, Error> {
    ensure_directory(root)?;
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn collect_files(root: &Path, directory: &Path, files: &mut Vec<ReleaseFile>) -> Result<(), Error> {
    for entry in fs::read_dir(directory)? {
        collect_entry(root, &entry?.path(), files)?;
    }
    Ok(())
}

fn collect_entry(root: &Path, path: &Path, files: &mut Vec<ReleaseFile>) -> Result<(), Error> {
    let name = release_path(root, path)?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        collect_files(root, path, files)?;
    } else if metadata.is_file() {
        files.push(inventory_entry(path, name, metadata.len())?);
    } else {
        bail!("release contains a symlink or special file: {name}");
    }
    Ok(())
}

fn release_path(root: &Path, path: &Path) -> Result<String, Error> {
    let relative = path.strip_prefix(root)?;
    let name = relative
        .to_str()
        .context("release paths must be UTF-8")?
        .to_owned();
    if relative.components().any(is_control_path) {
        bail!("private or Git control path in release: {name}");
    }
    if name.contains('\\') || name.chars().any(char::is_control) {
        bail!("unsafe release path");
    }
    Ok(name)
}

fn inventory_entry(path: &Path, name: String, bytes: u64) -> Result<ReleaseFile, Error> {
    // GitHub's ordinary Git transport rejects files at/over 100 MiB.
    if bytes >= 100 * 1024 * 1024 {
        bail!("release file is too large for Git: {name}");
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(ReleaseFile {
        path: name,
        bytes,
        sha256: hex(&hasher.finalize()),
    })
}

fn is_control_path(component: Component<'_>) -> bool {
    let Component::Normal(name) = component else {
        return true;
    };
    name.to_str().is_none_or(|name| {
        [
            ".git",
            ".github",
            ".gitattributes",
            ".gitmodules",
            ".berlin",
        ]
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
    })
}

pub(crate) fn copy_site(
    source: &Path,
    destination: &Path,
    files: &[ReleaseFile],
) -> Result<(), Error> {
    fs::create_dir(destination)?;
    for file in files {
        copy_release_file(&source.join(&file.path), &destination.join(&file.path))?;
    }
    if inventory(destination)? != files {
        bail!("release changed during copying");
    }
    sync_tree(destination)?;
    Ok(())
}

fn copy_release_file(source: &Path, target: &Path) -> Result<(), Error> {
    fs::create_dir_all(target.parent().context("file has no parent")?)?;
    let mut output = File::create(target)?;
    std::io::copy(&mut File::open(source)?, &mut output)?;
    output.sync_all().map_err(Into::into)
}

fn add_file(root: &Path, path: &str, bytes: &[u8]) -> Result<(), Error> {
    let path = root.join(path);
    if path.try_exists()? {
        ensure_file(&path)?;
        if fs::read(&path)? != bytes {
            bail!("release notice conflicts with {}", path.display());
        }
        return Ok(());
    }
    fs::create_dir_all(path.parent().context("file has no parent")?)?;
    write_synced_file(&path, bytes)
}

fn write_synced_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all().map_err(Into::into)
}

pub(crate) fn state_directory(root: &Path, name: &str) -> Result<PathBuf, Error> {
    let state = root.join(".berlin");
    for path in [&state, &state.join(name)] {
        match fs::create_dir(path) {
            Ok(()) => sync_directory(path.parent().context("directory has no parent")?)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        ensure_directory(path)?;
    }
    Ok(state.join(name))
}

pub(crate) fn atomic_json(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    atomic_file(path, |file| {
        serde_json::to_writer_pretty(&mut *file, value)?;
        Ok(file.write_all(b"\n")?)
    })
}

pub(crate) fn atomic_file(
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<(), Error>,
) -> Result<(), Error> {
    let parent = path.parent().context("state file has no parent")?;
    ensure_directory(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    sync_directory(parent)
}

fn sync_tree(path: &Path) -> Result<(), Error> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync_tree(&entry.path())?;
        }
    }
    sync_directory(path)
}

pub(crate) fn sync_directory(path: &Path) -> Result<(), Error> {
    File::open(path)?.sync_all()?;
    Ok(())
}
pub(crate) fn ensure_directory(path: &Path) -> Result<(), Error> {
    if !fs::symlink_metadata(path)?.is_dir() {
        bail!("expected a real directory: {}", path.display());
    }
    Ok(())
}
pub(crate) fn ensure_file(path: &Path) -> Result<(), Error> {
    if !fs::symlink_metadata(path)?.is_file() {
        bail!("expected a regular file: {}", path.display());
    }
    Ok(())
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod captured_bytes_tests {
    use super::*;

    #[test]
    fn a_later_read_rechecks_the_consumed_bytes_even_when_size_is_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let original = br#"{"title":"Approved"}"#;
        let file = ReleaseFile {
            path: "articles.json".into(),
            bytes: original.len() as u64,
            sha256: digest(original),
        };
        fs::write(root.path().join(&file.path), original).unwrap();
        let captured = read_verified_file(root.path(), &file, 1024).unwrap();
        fs::write(root.path().join(&file.path), br#"{"title":"Tampered"}"#).unwrap();
        assert!(read_verified_file(root.path(), &file, 1024).is_err());
        assert_eq!(captured, original);
    }
}
