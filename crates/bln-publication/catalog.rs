use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use berlin_content::DocumentCollection;
use berlin_document::Document;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    Code, ContentRef, Diagnostic, DuplicateResourceTarget, ExcerptRef, ExternalRecord,
    ExternalResourceCollection, PublicationLimits, ResourceCapability, ResourceDescriptor,
    ResourceId, ResourceInputEvidence, ResourceKind, ResourceLimits, ResourceOrigin, ResourceRef,
    ResourceSource, Result, Stage, fingerprint, topic_key,
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PublicationOptions {
    pub source_site_url: Option<Url>,
    pub limits: PublicationLimits,
    pub resource_limits: ResourceLimits,
}

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    documents: Arc<DocumentCollection>,
    position: usize,
    pub source_sha256: String,
    pub document_digest: String,
    pub original_url: Option<Url>,
    pub anchors: BTreeSet<String>,
}
impl CatalogEntry {
    pub fn document(&self) -> &Document {
        &self.documents.as_slice()[self.position]
    }
}

#[derive(Clone, Debug)]
pub struct RepositoryEntry {
    pub snapshot: Arc<berlin_git::Snapshot>,
    pub original_url: Option<Url>,
}

/// Shared source storage; external metadata never becomes a semantic Document.
#[derive(Clone, Debug)]
pub enum ResourceHandle {
    Local(Arc<CatalogEntry>),
    External(Arc<ExternalRecord>),
    Repository(Arc<RepositoryEntry>),
}
impl ResourceHandle {
    pub fn try_local_document(&self) -> Result<&Document> {
        match self {
            Self::Local(entry) => Ok(entry.document()),
            Self::External(_) | Self::Repository(_) => Err(Diagnostic::new(
                Code::UnsupportedChannelFeature,
                Stage::Capability,
                "external references do not contain excerptable semantic content",
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResourceEntry {
    descriptor: ResourceDescriptor,
    source: ResourceSource,
    handle: ResourceHandle,
}
impl ResourceEntry {
    pub fn descriptor(&self) -> &ResourceDescriptor {
        &self.descriptor
    }
    pub fn source(&self) -> &ResourceSource {
        &self.source
    }
    pub fn handle(&self) -> &ResourceHandle {
        &self.handle
    }
    pub fn original_url(&self) -> Option<&str> {
        match &self.handle {
            ResourceHandle::Local(entry) => entry.original_url.as_ref().map(Url::as_str),
            ResourceHandle::External(entry) => Some(&entry.resource.url),
            ResourceHandle::Repository(entry) => entry.original_url.as_ref().map(Url::as_str),
        }
    }
    pub fn reference(&self) -> ResourceRef {
        ResourceRef::new(self.descriptor.id.clone())
    }
}

#[derive(Debug)]
struct CatalogSnapshot {
    citations: Vec<crate::git::Citation>,
    link_validation: std::sync::OnceLock<Result<()>>,
    entries: BTreeMap<ResourceId, ResourceEntry>,
    drafts: BTreeSet<String>,
    options: PublicationOptions,
    input_digest: String,
    original_urls_digest: String,
    kinds: BTreeMap<ResourceKind, BTreeSet<ResourceId>>,
    origins: BTreeMap<ResourceOrigin, BTreeSet<ResourceId>>,
    topics: BTreeMap<String, BTreeSet<ResourceId>>,
    duplicate_targets: Vec<DuplicateResourceTarget>,
    input_sources: Vec<ResourceInputEvidence>,
}

/// One index build and one owned document per source. Clones share the snapshot;
/// cards and repeated placements retain references, never copied source bodies.
#[derive(Clone, Debug)]
pub struct PublicationCatalog {
    snapshot: Arc<CatalogSnapshot>,
}

impl PublicationCatalog {
    pub fn excluded_drafts(&self) -> usize {
        self.snapshot.drafts.len()
    }
    pub fn local_documents(&self) -> impl Iterator<Item = &Document> {
        self.resources().filter_map(|entry| match entry.handle() {
            ResourceHandle::Local(local) => Some(local.document()),
            ResourceHandle::External(_) | ResourceHandle::Repository(_) => None,
        })
    }
    pub fn validate_local_links(&self) -> Result<()> {
        self.snapshot
            .link_validation
            .get_or_init(|| {
                for document in self.local_documents() {
                    for reference in document.references() {
                        let target = ResourceId::local(&reference.link.target.0)?;
                        if !self.snapshot.entries.contains_key(&target) {
                            return Err(Diagnostic::new(
                                Code::UnresolvedReference,
                                Stage::Resolution,
                                "local link target is absent from the eligible catalog",
                            )
                            .source(&document.id.0, Some(&reference.link.anchor.0)));
                        }
                    }
                }
                Ok(())
            })
            .clone()
    }
    pub fn new(documents: DocumentCollection, options: PublicationOptions) -> Result<Self> {
        Self::with_resources(documents, ExternalResourceCollection::default(), options)
    }

    pub fn with_resources(
        documents: DocumentCollection,
        external: ExternalResourceCollection,
        options: PublicationOptions,
    ) -> Result<Self> {
        Self::with_resource_urls(documents, external, options, BTreeMap::new())
    }

    pub fn with_original_urls(
        documents: DocumentCollection,
        options: PublicationOptions,
        mappings: BTreeMap<String, Url>,
    ) -> Result<Self> {
        Self::with_resource_urls(
            documents,
            ExternalResourceCollection::default(),
            options,
            mappings,
        )
    }

    pub fn with_resource_urls(
        documents: DocumentCollection,
        external: ExternalResourceCollection,
        options: PublicationOptions,
        mappings: BTreeMap<String, Url>,
    ) -> Result<Self> {
        Self::with_document_batches(vec![Arc::new(documents)], external, options, mappings)
    }
    /// Runtime batches retain their captured semantic document storage. Catalog
    /// construction and repeated composition never clone authored bodies.
    pub fn with_document_batches(
        batches: Vec<Arc<DocumentCollection>>,
        external: ExternalResourceCollection,
        options: PublicationOptions,
        mappings: BTreeMap<String, Url>,
    ) -> Result<Self> {
        Self::with_sources(Vec::new(), batches, external, options, mappings)
    }

    pub fn with_sources(
        repositories: Vec<Arc<berlin_git::Snapshot>>,
        batches: Vec<Arc<DocumentCollection>>,
        external: ExternalResourceCollection,
        options: PublicationOptions,
        mappings: BTreeMap<String, Url>,
    ) -> Result<Self> {
        options.limits.validate()?;
        options.resource_limits.validate()?;
        check_catalog_source_count(
            &batches,
            &external,
            repositories.len(),
            &options.resource_limits,
        )?;
        let sources = repository_index(repositories)?;
        let (mut capture, citations) =
            Self::capture_with_git(&sources, batches, &external, options, &mappings)?;
        for repo in sources.into_values() {
            capture.add_repository(repo)?;
        }
        let mut snapshot = capture.finish(external.duplicate_targets().to_vec())?;
        snapshot.citations = citations;
        Ok(Self {
            snapshot: Arc::new(snapshot),
        })
    }

    fn capture_with_git(
        sources: &BTreeMap<String, Arc<berlin_git::Snapshot>>,
        mut batches: Vec<Arc<DocumentCollection>>,
        external: &ExternalResourceCollection,
        options: PublicationOptions,
        mappings: &BTreeMap<String, Url>,
    ) -> Result<(CatalogCapture, Vec<crate::git::Citation>)> {
        let citations = crate::git_refs::resolve(&mut batches, sources, &options.limits)?;
        if !citations.is_empty() {
            crate::encoded_size(&citations, options.limits.property_bytes)?;
        }
        let capture = CatalogCapture::from_sources(options, batches, external, mappings)?;
        Ok((capture, citations))
    }

    pub fn citations(&self) -> &[crate::git::Citation] {
        &self.snapshot.citations
    }

    pub fn repository(&self, id: &str) -> Result<&berlin_git::Snapshot> {
        let entry = self.get(&ResourceId::git(id)?)?;
        let ResourceHandle::Repository(repo) = entry.handle() else {
            return Err(Diagnostic::new(
                Code::InvalidSource,
                Stage::Resolution,
                "expected a Git snapshot",
            ));
        };
        Ok(&repo.snapshot)
    }

    pub fn limits(&self) -> &PublicationLimits {
        &self.snapshot.options.limits
    }
    pub fn options(&self) -> &PublicationOptions {
        &self.snapshot.options
    }
    pub fn input_digest(&self) -> &str {
        &self.snapshot.input_digest
    }
    pub fn original_urls_digest(&self) -> &str {
        &self.snapshot.original_urls_digest
    }
    /// One immutable index is constructed by each catalog constructor. Cloning
    /// a catalog shares this snapshot rather than indexing the sources again.
    pub fn index_builds(&self) -> usize {
        1
    }
    pub fn len(&self) -> usize {
        self.snapshot.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.snapshot.entries.is_empty()
    }

    pub fn entry(&self, id: &str) -> Result<&CatalogEntry> {
        self.snapshot
            .entries
            .get(&ResourceId::local(id)?)
            .and_then(|entry| match &entry.handle {
                ResourceHandle::Local(local) => Some(local.as_ref()),
                _ => None,
            })
            .ok_or_else(|| {
                Diagnostic::new(
                    if self.snapshot.drafts.contains(id) {
                        Code::DraftSelection
                    } else {
                        Code::InvalidSource
                    },
                    Stage::Resolution,
                    "source does not exist or is not eligible; use a non-draft stable content ID",
                )
                .source(id, None)
            })
    }
    pub fn get(&self, id: &ResourceId) -> Result<&ResourceEntry> {
        self.snapshot.entries.get(id).ok_or_else(|| {
            Diagnostic::new(
                if id.origin() == ResourceOrigin::Local && self.snapshot.drafts.contains(id.leaf())
                {
                    Code::DraftSelection
                } else {
                    Code::InvalidSource
                },
                Stage::Resolution,
                "resource does not exist or is not publication-eligible",
            )
        })
    }
    pub fn resolve_resource(&self, reference: &ResourceRef) -> Result<&ResourceEntry> {
        let entry = self.get(&reference.id)?;
        if reference
            .expected_revision
            .as_ref()
            .is_some_and(|revision| revision != &entry.descriptor.revision)
        {
            return Err(Diagnostic::new(
                Code::SourceDigestMismatch,
                Stage::Resolution,
                "resource revision differs from its pinned reference",
            ));
        }
        if reference
            .expected_source_hash
            .as_ref()
            .is_some_and(|sha| sha != &entry.source.sha256)
        {
            return Err(Diagnostic::new(
                Code::SourceDigestMismatch,
                Stage::Resolution,
                "resource input hash differs from its pinned reference",
            ));
        }
        Ok(entry)
    }
    pub fn resources(&self) -> impl Iterator<Item = &ResourceEntry> {
        self.snapshot.entries.values()
    }
    pub fn by_kind(&self, kind: &ResourceKind) -> impl Iterator<Item = &ResourceId> {
        self.snapshot.kinds.get(kind).into_iter().flatten()
    }
    pub(crate) fn kind_index(&self, kind: &ResourceKind) -> Option<&BTreeSet<ResourceId>> {
        self.snapshot.kinds.get(kind)
    }
    pub(crate) fn origin_index(&self, origin: ResourceOrigin) -> Option<&BTreeSet<ResourceId>> {
        self.snapshot.origins.get(&origin)
    }
    pub(crate) fn topic_index(&self, topic: &str) -> Option<&BTreeSet<ResourceId>> {
        self.snapshot.topics.get(topic)
    }
    pub fn by_origin(&self, origin: ResourceOrigin) -> impl Iterator<Item = &ResourceId> {
        self.snapshot.origins.get(&origin).into_iter().flatten()
    }
    pub fn by_topic(&self, topic: &str) -> Result<impl Iterator<Item = &ResourceId>> {
        Ok(self
            .snapshot
            .topics
            .get(&topic_key(topic)?)
            .into_iter()
            .flatten())
    }
    pub fn duplicate_targets(&self) -> &[DuplicateResourceTarget] {
        &self.snapshot.duplicate_targets
    }
    pub fn input_sources(&self) -> &[ResourceInputEvidence] {
        &self.snapshot.input_sources
    }
    pub fn work_ref(&self, id: &str) -> Result<ContentRef> {
        self.entry(id)?;
        Ok(ContentRef::new(id))
    }
    pub fn pinned_work_ref(&self, reference: ContentRef) -> Result<ContentRef> {
        self.resolve(&reference)?;
        Ok(reference)
    }
    pub fn section_ref(&self, id: &str, section: &str) -> Result<ExcerptRef> {
        crate::model::identifier(section)?;
        Ok(ExcerptRef {
            source: self.work_ref(id)?,
            section: Some(section.into()),
        })
    }
    pub fn document_excerpt(&self, id: &str) -> Result<ExcerptRef> {
        Ok(ExcerptRef {
            source: self.work_ref(id)?,
            section: None,
        })
    }
    pub fn resolve(&self, reference: &ContentRef) -> Result<&CatalogEntry> {
        let entry = self.entry(&reference.id.0)?;
        for (name, expected, actual) in [
            (
                "source SHA-256",
                &reference.expected_source_hash,
                &entry.source_sha256,
            ),
            (
                "mapped document digest",
                &reference.expected_document_digest,
                &entry.document_digest,
            ),
        ] {
            if let Some(expected) = expected
                && expected != actual
            {
                return Err(Diagnostic::new(
                    Code::SourceDigestMismatch,
                    Stage::Resolution,
                    format!("{name}: expected {expected}, observed {actual}"),
                )
                .source(&reference.id.0, None));
            }
        }
        Ok(entry)
    }
}

fn repository_index(
    repositories: Vec<Arc<berlin_git::Snapshot>>,
) -> Result<BTreeMap<String, Arc<berlin_git::Snapshot>>> {
    let mut sources = BTreeMap::new();
    for repo in repositories {
        if sources.insert(repo.config.id.clone(), repo).is_some() {
            return Err(Diagnostic::new(
                Code::DuplicateResource,
                Stage::Resolution,
                "duplicate Git repository ID",
            ));
        }
    }
    Ok(sources)
}

struct CatalogCapture {
    options: PublicationOptions,
    base: Option<Url>,
    entries: BTreeMap<ResourceId, ResourceEntry>,
    drafts: BTreeSet<String>,
    seen: BTreeSet<String>,
    descriptor_bytes: usize,
    input_sources: BTreeMap<(String, String), ResourceInputEvidence>,
}

impl CatalogCapture {
    fn from_sources(
        options: PublicationOptions,
        batches: Vec<Arc<DocumentCollection>>,
        external: &ExternalResourceCollection,
        mappings: &BTreeMap<String, Url>,
    ) -> Result<Self> {
        let mut capture = Self::new(options)?;
        capture.add_external_inputs(external)?;
        for documents in batches {
            capture.add_documents(&documents, mappings)?;
        }
        capture.check_mapping_targets(mappings)?;
        for record in external.records() {
            capture.add_external(record)?;
        }
        Ok(capture)
    }

    fn new(options: PublicationOptions) -> Result<Self> {
        let base = options
            .source_site_url
            .as_ref()
            .map(mount_url)
            .transpose()?;
        if base
            .as_ref()
            .is_some_and(|url| url.as_str().len() > options.resource_limits.url_bytes)
        {
            return Err(catalog_limit("source URL byte limit exceeded"));
        }
        Ok(Self {
            options,
            base,
            entries: BTreeMap::new(),
            drafts: BTreeSet::new(),
            seen: BTreeSet::new(),
            descriptor_bytes: 0,
            input_sources: BTreeMap::new(),
        })
    }

    fn add_external_inputs(&mut self, external: &ExternalResourceCollection) -> Result<()> {
        for input in external.input_sources() {
            self.check_input_capacity()?;
            input.validate()?;
            self.charge(input)?;
            self.input_sources.insert(
                (input.namespace.clone(), input.logical_name.clone()),
                input.clone(),
            );
        }
        Ok(())
    }

    fn add_documents(
        &mut self,
        documents: &Arc<DocumentCollection>,
        mappings: &BTreeMap<String, Url>,
    ) -> Result<()> {
        for (position, document) in documents.as_slice().iter().enumerate() {
            self.check_document_identity(document)?;
            if document.metadata.draft {
                self.drafts.insert(document.id.0.clone());
            } else {
                self.store_document(documents, position, document, mappings)?;
            }
        }
        Ok(())
    }

    fn check_document_identity(&mut self, document: &Document) -> Result<()> {
        if document.id.0.len() > self.options.resource_limits.id_bytes {
            return Err(catalog_limit("local resource identity byte limit exceeded"));
        }
        if !self.seen.insert(document.id.0.clone()) {
            return Err(duplicate_local_source());
        }
        Ok(())
    }

    fn store_document(
        &mut self,
        documents: &Arc<DocumentCollection>,
        position: usize,
        document: &Document,
        mappings: &BTreeMap<String, Url>,
    ) -> Result<()> {
        let kind = ResourceKind::from_document(&document.kind)?;
        validate_document_descriptor(document, &self.options)?;
        let resource_id = ResourceId::local(&document.id.0)?;
        if self.entries.contains_key(&resource_id) {
            return Err(duplicate_local_source());
        }
        let entry =
            self.document_entry(documents, position, document, mappings, &resource_id, kind)?;
        charge_descriptor(
            &entry.descriptor,
            &entry.source,
            &self.options,
            &mut self.descriptor_bytes,
        )?;
        self.add_local_input(entry.source.input())?;
        self.entries.insert(resource_id, entry);
        Ok(())
    }

    fn document_entry(
        &mut self,
        documents: &Arc<DocumentCollection>,
        position: usize,
        document: &Document,
        mappings: &BTreeMap<String, Url>,
        resource_id: &ResourceId,
        kind: ResourceKind,
    ) -> Result<ResourceEntry> {
        let original_url = self.capture_original_url(document, mappings.get(&document.id.0))?;
        let local = Arc::new(capture_document(
            documents,
            position,
            document,
            original_url,
        )?);
        let descriptor = local_descriptor(resource_id.clone(), kind, &local)?;
        let source = local_source(&local);
        Ok(ResourceEntry {
            descriptor,
            source,
            handle: ResourceHandle::Local(local),
        })
    }

    fn capture_original_url(
        &mut self,
        document: &Document,
        mapping: Option<&Url>,
    ) -> Result<Option<Url>> {
        let original = original_url(
            document,
            mapping,
            self.base.as_ref(),
            self.options.resource_limits.url_bytes,
        )?;
        if let Some(url) = &original {
            check_original_url_budget(url, self.options.resource_limits.url_bytes)?;
            self.charge(url.as_str())?;
        }
        Ok(original)
    }

    fn add_local_input(&mut self, input: ResourceInputEvidence) -> Result<()> {
        let key = (input.namespace.clone(), input.logical_name.clone());
        if !self.input_sources.contains_key(&key) {
            self.check_input_capacity()?;
            self.charge(&input)?;
            self.input_sources.insert(key, input);
        }
        Ok(())
    }

    fn check_input_capacity(&self) -> Result<()> {
        if self.input_sources.len() >= self.options.resource_limits.catalog_items {
            return Err(catalog_limit("catalog input source count exceeded"));
        }
        Ok(())
    }

    fn charge(&mut self, value: &(impl Serialize + ?Sized)) -> Result<()> {
        charge_catalog(value, &self.options, &mut self.descriptor_bytes)
    }

    fn check_mapping_targets(&self, mappings: &BTreeMap<String, Url>) -> Result<()> {
        if let Some(id) = mappings.keys().find(|id| {
            !ResourceId::local(id).is_ok_and(|resource| self.entries.contains_key(&resource))
        }) {
            return Err(Diagnostic::new(
                Code::InvalidSource,
                Stage::Resolution,
                "original URL mapping must name an eligible source",
            )
            .source(id, None));
        }
        Ok(())
    }

    fn add_repository(&mut self, repo: Arc<berlin_git::Snapshot>) -> Result<()> {
        let id = ResourceId::git(&repo.config.id)?;
        let original_url = self.repository_url(&repo)?;
        let evidence = crate::git::Evidence::from_snapshot(&repo)?;
        let revision = evidence.digest()?;
        let descriptor = Self::git_descriptor(&id, &repo, revision.clone())?;
        let source = ResourceSource {
            namespace: "git".into(),
            logical_name: format!("repositories/{}", repo.config.id),
            sha256: revision,
            record: 1,
        };
        charge_descriptor(
            &descriptor,
            &source,
            &self.options,
            &mut self.descriptor_bytes,
        )?;
        self.charge(&evidence)?;
        self.add_local_input(source.input())?;
        self.entries.insert(
            id,
            ResourceEntry {
                descriptor,
                source,
                handle: ResourceHandle::Repository(Arc::new(RepositoryEntry {
                    snapshot: repo,
                    original_url,
                })),
            },
        );
        Ok(())
    }

    fn repository_url(&mut self, repo: &berlin_git::Snapshot) -> Result<Option<Url>> {
        let home = crate::git::route(repo, &crate::git::Page::Home);
        crate::validate_site_route(&home)?;
        let Some(base) = &self.base else {
            return Ok(None);
        };
        let url = base
            .join(&home)
            .map_err(|e| Diagnostic::new(Code::UnsafeUrl, Stage::Resolution, e.to_string()))?;
        check_original_url_budget(&url, self.options.resource_limits.url_bytes)?;
        self.charge(url.as_str())?;
        Ok(Some(url))
    }

    fn git_descriptor(
        id: &ResourceId,
        repo: &berlin_git::Snapshot,
        revision: String,
    ) -> Result<ResourceDescriptor> {
        Ok(ResourceDescriptor {
            schema_version: 1,
            id: id.clone(),
            origin: ResourceOrigin::Git,
            kind: "repository".parse()?,
            title: repo.config.id.clone(),
            description: None,
            authors: vec![],
            topics: vec![],
            published: None,
            added: None,
            capabilities: BTreeSet::from([
                ResourceCapability::Linkable,
                ResourceCapability::HasGitTree,
            ]),
            revision,
        })
    }

    fn add_external(&mut self, record: &ExternalRecord) -> Result<()> {
        let resource = &record.resource;
        resource
            .as_ref()
            .clone()
            .normalized(&self.options.resource_limits, &self.options.limits)?;
        let id = resource.resource_id()?;
        let descriptor = ResourceDescriptor {
            schema_version: 1,
            id: id.clone(),
            origin: ResourceOrigin::External,
            kind: resource.kind.clone(),
            title: resource.title.clone(),
            description: resource.description.clone(),
            authors: resource.authors.clone(),
            topics: resource.topics.clone(),
            published: resource.published.clone(),
            added: resource.added.clone(),
            capabilities: resource.capabilities(),
            revision: record.revision.clone(),
        };
        charge_descriptor(
            &descriptor,
            &record.source,
            &self.options,
            &mut self.descriptor_bytes,
        )?;
        self.charge(resource.as_ref())?;
        self.entries.insert(
            id,
            ResourceEntry {
                descriptor,
                source: record.source.clone(),
                handle: ResourceHandle::External(Arc::new(record.clone())),
            },
        );
        Ok(())
    }

    fn finish(self, duplicate_targets: Vec<DuplicateResourceTarget>) -> Result<CatalogSnapshot> {
        let CatalogIndices {
            kinds,
            origins,
            topics,
        } = CatalogIndices::build(&self.entries)?;
        let input_sources = self.input_sources.into_values().collect::<Vec<_>>();
        let input_digest = fingerprint(
            "resource-catalog/v1",
            &(
                self.entries
                    .values()
                    .map(|entry| (&entry.descriptor, &entry.source))
                    .collect::<Vec<_>>(),
                &input_sources,
            ),
        )?;
        let original_urls_digest = fingerprint(
            "resource-original-urls/v1",
            &self
                .entries
                .iter()
                .map(|(id, entry)| (id, entry.original_url()))
                .collect::<BTreeMap<_, _>>(),
        )?;
        Ok(CatalogSnapshot {
            citations: Vec::new(),
            link_validation: std::sync::OnceLock::new(),
            entries: self.entries,
            drafts: self.drafts,
            options: self.options,
            input_digest,
            original_urls_digest,
            kinds,
            origins,
            topics,
            duplicate_targets,
            input_sources,
        })
    }
}

#[derive(Default)]
struct CatalogIndices {
    kinds: BTreeMap<ResourceKind, BTreeSet<ResourceId>>,
    origins: BTreeMap<ResourceOrigin, BTreeSet<ResourceId>>,
    topics: BTreeMap<String, BTreeSet<ResourceId>>,
}

impl CatalogIndices {
    fn build(entries: &BTreeMap<ResourceId, ResourceEntry>) -> Result<Self> {
        let mut indices = Self::default();
        for (id, entry) in entries {
            indices
                .kinds
                .entry(entry.descriptor.kind.clone())
                .or_default()
                .insert(id.clone());
            indices
                .origins
                .entry(entry.descriptor.origin)
                .or_default()
                .insert(id.clone());
            for tag in &entry.descriptor.topics {
                indices
                    .topics
                    .entry(topic_key(tag)?)
                    .or_default()
                    .insert(id.clone());
            }
        }
        Ok(indices)
    }
}

fn catalog_limit(detail: &'static str) -> Diagnostic {
    Diagnostic::new(Code::ResourceLimit, Stage::Resolution, detail)
}

fn duplicate_local_source() -> Diagnostic {
    Diagnostic::new(
        Code::DuplicateResource,
        Stage::Resolution,
        "duplicate local source identity",
    )
}

fn check_catalog_source_count(
    batches: &[Arc<DocumentCollection>],
    external: &ExternalResourceCollection,
    repositories: usize,
    limits: &ResourceLimits,
) -> Result<()> {
    let count = batches
        .iter()
        .try_fold(repositories, |total, batch| total.checked_add(batch.len()))
        .unwrap_or(usize::MAX);
    if external.len() > limits.catalog_items
        || count > limits.catalog_items.saturating_sub(external.len())
    {
        return Err(catalog_limit("catalog source count exceeded"));
    }
    Ok(())
}

fn validate_document_descriptor(document: &Document, options: &PublicationOptions) -> Result<()> {
    let metadata = &document.metadata;
    if metadata.tags.len() > options.resource_limits.topics_per_resource
        || metadata.authors.len() > options.resource_limits.authors_per_resource
    {
        return Err(catalog_limit("local resource topic/author count exceeded"));
    }
    document.validate().map_err(|_| {
        Diagnostic::new(
            Code::InvalidSource,
            Stage::Resolution,
            "local source failed semantic validation",
        )
    })?;
    let texts = metadata
        .title
        .iter()
        .chain(&metadata.description)
        .chain(&metadata.authors)
        .chain(&metadata.tags);
    if texts
        .into_iter()
        .any(|text| text.len() > options.limits.string_bytes)
    {
        return Err(catalog_limit("local descriptor string budget exceeded"));
    }
    Ok(())
}

fn original_url(
    document: &Document,
    mapping: Option<&Url>,
    base: Option<&Url>,
    url_bytes: usize,
) -> Result<Option<Url>> {
    if let Some(url) = mapping {
        check_original_url_budget(url, url_bytes)?;
        validate_public_url(url)?;
        return Ok(Some(url.clone()));
    }
    base.map(|base| derived_original_url(base, document))
        .transpose()
}

fn check_original_url_budget(url: &Url, url_bytes: usize) -> Result<()> {
    if url.as_str().len() > url_bytes {
        return Err(catalog_limit("original URL byte limit exceeded"));
    }
    Ok(())
}

fn derived_original_url(base: &Url, document: &Document) -> Result<Url> {
    let route = berlin_content::document_route(document).map_err(|error| {
        Diagnostic::new(Code::InvalidSource, Stage::Resolution, error.to_string())
            .source(&document.id.0, None)
    })?;
    base.join(&route)
        .map_err(|error| Diagnostic::new(Code::UnsafeUrl, Stage::Resolution, error.to_string()))
}

fn capture_document(
    documents: &Arc<DocumentCollection>,
    position: usize,
    document: &Document,
    original_url: Option<Url>,
) -> Result<CatalogEntry> {
    // Post-mapping semantics exclude the local source location. The separate
    // source SHA-256 pins the original bytes.
    let document_digest = fingerprint(
        "document/v1",
        &(
            &document.kind,
            &document.metadata,
            &document.blocks,
            &document.relations,
        ),
    )?;
    let anchors = document
        .anchor_ids()
        .map_err(|error| {
            Diagnostic::new(Code::InvalidSource, Stage::Resolution, error.to_string())
                .source(&document.id.0, None)
        })?
        .into_iter()
        .collect();
    Ok(CatalogEntry {
        source_sha256: document.provenance.source_hash.clone(),
        document_digest,
        original_url,
        anchors,
        documents: documents.clone(),
        position,
    })
}

fn local_descriptor(
    id: ResourceId,
    kind: ResourceKind,
    local: &CatalogEntry,
) -> Result<ResourceDescriptor> {
    let metadata = &local.document().metadata;
    let mut topics = BTreeMap::new();
    let mut display = metadata.tags.clone();
    display.sort();
    for tag in display {
        topics
            .entry(topic_key(&tag)?)
            .or_insert_with(|| tag.trim().to_owned());
    }
    Ok(ResourceDescriptor {
        schema_version: 1,
        id,
        origin: ResourceOrigin::Local,
        kind,
        title: metadata.title.clone().unwrap_or_default(),
        description: metadata.description.clone(),
        authors: metadata.authors.clone(),
        topics: topics.into_values().collect(),
        published: metadata.published.clone(),
        added: None,
        capabilities: local_capabilities(local),
        revision: local.document_digest.clone(),
    })
}

fn local_capabilities(local: &CatalogEntry) -> BTreeSet<ResourceCapability> {
    let metadata = &local.document().metadata;
    let mut capabilities = BTreeSet::from([
        ResourceCapability::Excerptable,
        ResourceCapability::HasSemanticBody,
    ]);
    if local.original_url.is_some() {
        capabilities.insert(ResourceCapability::Linkable);
    }
    if metadata.preview.is_some() {
        capabilities.insert(ResourceCapability::HasPreview);
    }
    if metadata.published.is_some() {
        capabilities.insert(ResourceCapability::HasDate);
    }
    capabilities
}

fn local_source(local: &CatalogEntry) -> ResourceSource {
    ResourceSource {
        namespace: "documents".into(),
        logical_name: format!(
            "documents/{}",
            crate::input_digest(local.document().id.0.as_bytes())
        ),
        sha256: local.source_sha256.clone(),
        record: 1,
    }
}

fn charge_descriptor(
    descriptor: &ResourceDescriptor,
    source: &ResourceSource,
    options: &PublicationOptions,
    total: &mut usize,
) -> Result<()> {
    source.validate()?;
    charge_catalog(&(descriptor, source), options, total)
}
fn charge_catalog(
    value: &(impl Serialize + ?Sized),
    options: &PublicationOptions,
    total: &mut usize,
) -> Result<()> {
    let bytes = crate::canonical_bytes(&value)?.len();
    *total = total.checked_add(bytes).ok_or_else(|| {
        Diagnostic::new(
            Code::ResourceLimit,
            Stage::Resolution,
            "catalog descriptor size overflow",
        )
    })?;
    if *total > options.resource_limits.descriptor_bytes {
        return Err(Diagnostic::new(
            Code::ResourceLimit,
            Stage::Resolution,
            "catalog descriptor byte limit exceeded",
        ));
    }
    Ok(())
}

pub fn validate_public_url(url: &Url) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Diagnostic::new(
            Code::UnsafeUrl,
            Stage::Resolution,
            "public URLs require HTTP(S), a host and no credentials",
        ));
    }
    Ok(())
}

pub fn mount_url(url: &Url) -> Result<Url> {
    validate_public_url(url)?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(Diagnostic::new(
            Code::UnsafeUrl,
            Stage::Resolution,
            "site mount cannot contain a query or fragment",
        ));
    }
    let mut url = url.clone();
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    Ok(url)
}
