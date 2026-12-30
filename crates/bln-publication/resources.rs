//! Format-neutral resource metadata. No filesystem, remote I/O or presentation.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::{Ipv4Addr, Ipv6Addr},
    str::FromStr,
    sync::Arc,
};

use berlin_document::{DocumentKind, PublicationDate};
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::{Code, Diagnostic, PublicationLimits, Result, Stage, fingerprint};

pub const RESOURCE_SCHEMA_VERSION: u32 = 1;

fn invalid(detail: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Code::InvalidResource, Stage::Resolution, detail)
}
fn limit(detail: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Code::ResourceLimit, Stage::Resolution, detail)
}
fn version_one() -> u32 {
    RESOURCE_SCHEMA_VERSION
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceOrigin {
    Git,
    Local,
    External,
}

/// Stable identity; the namespace is part of its canonical serialized value.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ResourceId(String);

impl ResourceId {
    pub fn local(value: &str) -> Result<Self> {
        format!("local:{value}").parse()
    }
    pub fn git(value: &str) -> Result<Self> {
        format!("git:{value}").parse()
    }
    pub fn external(value: &str) -> Result<Self> {
        format!("external:{value}").parse()
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn leaf(&self) -> &str {
        self.0.split_once(':').expect("validated ID").1
    }
    pub fn origin(&self) -> ResourceOrigin {
        if self.0.starts_with("git:") {
            ResourceOrigin::Git
        } else if self.0.starts_with("local:") {
            ResourceOrigin::Local
        } else {
            ResourceOrigin::External
        }
    }
}
impl FromStr for ResourceId {
    type Err = Diagnostic;
    fn from_str(value: &str) -> Result<Self> {
        let bad = || {
            Diagnostic::new(
                Code::InvalidIdentifier,
                Stage::Resolution,
                "resource ID requires local:, git: or external: namespace and a bounded nonempty identity",
            )
        };
        let (namespace, leaf) = value.split_once(':').ok_or_else(bad)?;
        if !matches!(namespace, "local" | "external" | "git")
            || leaf.is_empty()
            || leaf.len() > 256
            || leaf.trim() != leaf
            || leaf.chars().any(char::is_control)
            || (namespace != "local"
                && !leaf
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':')))
        {
            return Err(bad());
        }
        Ok(Self(value.into()))
    }
}
impl TryFrom<String> for ResourceId {
    type Error = Diagnostic;
    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}
impl From<ResourceId> for String {
    fn from(value: ResourceId) -> Self {
        value.0
    }
}
impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ResourceKind(String);
impl ResourceKind {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn from_document(kind: &DocumentKind) -> Result<Self> {
        match kind {
            DocumentKind::Article => "article".parse(),
            DocumentKind::Guide => "guide".parse(),
            DocumentKind::Note => "note".parse(),
            DocumentKind::SocialPost => "social_post".parse(),
            DocumentKind::Custom(name) if name.len() > 128 => Err(Diagnostic::new(
                Code::UnknownResourceKind,
                Stage::Resolution,
                "custom resource kind exceeds its byte limit",
            )),
            DocumentKind::Custom(name) if name.contains(':') => name.parse(),
            DocumentKind::Custom(name) => format!("custom:{name}").parse(),
        }
    }
}
impl FromStr for ResourceKind {
    type Err = Diagnostic;
    fn from_str(value: &str) -> Result<Self> {
        let name = |s: &str| {
            !s.is_empty()
                && s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        };
        let custom = value
            .split_once(':')
            .is_some_and(|(ns, kind)| name(ns) && name(kind));
        if value.len() > 128
            || !(custom
                || matches!(
                    value,
                    "article"
                        | "guide"
                        | "note"
                        | "repository"
                        | "paper"
                        | "documentation"
                        | "video"
                        | "website"
                        | "social_post"
                ))
        {
            return Err(Diagnostic::new(
                Code::UnknownResourceKind,
                Stage::Resolution,
                "kind must be a registered builtin or a namespace:name extension",
            ));
        }
        Ok(Self(value.into()))
    }
}
impl TryFrom<String> for ResourceKind {
    type Error = Diagnostic;
    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}
impl From<ResourceKind> for String {
    fn from(value: ResourceKind) -> Self {
        value.0
    }
}

/// Additional downward-only limits. Existing composition ceilings are unchanged.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceLimits {
    pub catalog_items: usize,
    pub descriptor_bytes: usize,
    pub file_bytes: usize,
    pub id_bytes: usize,
    pub url_bytes: usize,
    pub topics_per_resource: usize,
    pub authors_per_resource: usize,
    pub query_terms: usize,
    pub query_work: usize,
}
impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            catalog_items: 10_000,
            descriptor_bytes: 8 * 1024 * 1024,
            file_bytes: 8 * 1024 * 1024,
            id_bytes: 256,
            url_bytes: 8192,
            topics_per_resource: 64,
            authors_per_resource: 64,
            query_terms: 64,
            query_work: 10_000_000,
        }
    }
}
impl ResourceLimits {
    pub fn validate(&self) -> Result<()> {
        let max = Self::default();
        for (actual, ceiling) in [
            (self.catalog_items, max.catalog_items),
            (self.descriptor_bytes, max.descriptor_bytes),
            (self.file_bytes, max.file_bytes),
            (self.id_bytes, max.id_bytes),
            (self.url_bytes, max.url_bytes),
            (self.topics_per_resource, max.topics_per_resource),
            (self.authors_per_resource, max.authors_per_resource),
            (self.query_terms, max.query_terms),
            (self.query_work, max.query_work),
        ] {
            if actual == 0 || actual > ceiling {
                return Err(limit(
                    "resource limits must be positive and cannot exceed supported ceilings",
                ));
            }
        }
        Ok(())
    }
}

/// Validate without DNS or network I/O. Return the parsed URL only for comparison;
/// the authored string remains the navigation target, including query/fragment.
pub fn validate_resource_url(value: &str, maximum_bytes: usize) -> Result<Url> {
    if value.len() > maximum_bytes {
        return Err(limit("resource URL byte limit exceeded"));
    }
    if value
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '<' | '>' | '"'))
    {
        return Err(unsafe_resource_url());
    }
    let url = Url::parse(value).map_err(|_| unsafe_resource_url())?;
    check_resource_address(value, &url)?;
    Ok(url)
}

fn unsafe_resource_url() -> Diagnostic {
    Diagnostic::new(
        Code::UnsafeUrl,
        Stage::Resolution,
        "resource URL must be an absolute public HTTP(S) address without credentials or unsafe bytes",
    )
}

fn check_resource_address(value: &str, url: &Url) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || value
            .split_once("://")
            .and_then(|(_, s)| s.split(['/', '?', '#']).next())
            .is_some_and(|s| s.contains('@'))
    {
        return Err(unsafe_resource_url());
    }
    let host = url.host().ok_or_else(unsafe_resource_url)?;
    if public_host(host) {
        Ok(())
    } else {
        Err(unsafe_resource_url())
    }
}

fn public_host(host: Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => public_ipv4(ip),
        Host::Ipv6(ip) => public_ipv6(ip),
        Host::Domain(name) => public_domain(name),
    }
}

fn public_ipv4(ip: Ipv4Addr) -> bool {
    !reserved_ipv4_prefix(ip)
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_unspecified()
        && !ip.is_broadcast()
        && !ip.is_multicast()
}

fn reserved_ipv4_prefix(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 0 || first >= 240 || (first == 100 && (64..=127).contains(&second))
}

fn public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_ipv4(v4);
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || ip.is_multicast())
}

fn public_domain(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name.contains('.')
        && ![".localhost", ".local", ".internal"]
            .into_iter()
            .any(|suffix| name.ends_with(suffix))
}

pub fn topic_key(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(invalid(
            "topics must be nonempty, at most 256 bytes and contain no control characters",
        ));
    }
    Ok(if value.is_ascii() {
        value.to_ascii_lowercase()
    } else {
        value.into()
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceCapability {
    Linkable,
    Excerptable,
    HasPreview,
    HasDate,
    HasSemanticBody,
    HasGitTree,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourcePreview {
    pub url: String,
    pub alt: String,
}

/// An external reference is metadata, never a semantic document or remote snapshot.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalResource {
    #[serde(default = "version_one")]
    pub schema_version: u32,
    pub id: String,
    pub kind: ResourceKind,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub published: Option<PublicationDate>,
    #[serde(default)]
    pub added: Option<PublicationDate>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub preview: Option<ResourcePreview>,
    #[serde(default)]
    pub license_note: Option<String>,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub metadata_note: Option<String>,
}
impl ExternalResource {
    pub fn normalized(
        mut self,
        limits: &ResourceLimits,
        publication: &PublicationLimits,
    ) -> Result<Self> {
        limits.validate()?;
        publication.validate()?;
        self.validate_descriptor(limits)?;
        let mut budget = DescriptorBudget {
            limits,
            publication,
            bytes: 0,
        };
        self.charge_metadata(&mut budget)?;
        self.normalize_topics(&mut budget)?;
        if let Some(preview) = &self.preview {
            preview.validate_and_charge(&mut budget)?;
        }
        Ok(self)
    }

    fn validate_descriptor(&self, limits: &ResourceLimits) -> Result<()> {
        if self.schema_version != RESOURCE_SCHEMA_VERSION {
            return Err(Diagnostic::new(
                Code::UnknownVersion,
                Stage::Resolution,
                "unsupported external resource schema version",
            ));
        }
        ResourceId::external(&self.id)?;
        if self.id.len() > limits.id_bytes {
            return Err(limit("resource identity byte limit exceeded"));
        }
        validate_resource_url(&self.url, limits.url_bytes)?;
        if self.title.trim().is_empty() {
            return Err(invalid("resource title is required"));
        }
        if self.topics.len() > limits.topics_per_resource
            || self.authors.len() > limits.authors_per_resource
        {
            return Err(limit("resource topic or author count exceeded"));
        }
        Ok(())
    }

    fn charge_metadata(&self, budget: &mut DescriptorBudget<'_>) -> Result<()> {
        let fields = [self.id.as_str(), &self.url, &self.title, self.kind.as_str()];
        let optional = [
            &self.description,
            &self.publisher,
            &self.language,
            &self.license_note,
            &self.attribution,
            &self.metadata_note,
        ]
        .into_iter()
        .flatten();
        for text in fields.into_iter().chain(optional.map(String::as_str)) {
            budget.charge(text)?;
        }
        for author in &self.authors {
            if author.trim().is_empty() {
                return Err(invalid("resource author must not be empty"));
            }
            budget.charge(author)?;
        }
        Ok(())
    }

    fn normalize_topics(&mut self, budget: &mut DescriptorBudget<'_>) -> Result<()> {
        let mut topics = BTreeMap::<String, String>::new();
        // Stable spelling selection if several display spellings share one key.
        self.topics.sort();
        for topic in &self.topics {
            budget.charge(topic)?;
            topics
                .entry(topic_key(topic)?)
                .or_insert_with(|| topic.trim().into());
        }
        self.topics = topics.into_values().collect();
        Ok(())
    }
    pub fn resource_id(&self) -> Result<ResourceId> {
        ResourceId::external(&self.id)
    }
    pub fn revision(&self) -> Result<String> {
        fingerprint("resource-record/v1", self)
    }
    pub fn capabilities(&self) -> BTreeSet<ResourceCapability> {
        let mut set = BTreeSet::from([ResourceCapability::Linkable]);
        if self.preview.is_some() {
            set.insert(ResourceCapability::HasPreview);
        }
        if self.published.is_some() {
            set.insert(ResourceCapability::HasDate);
        }
        set
    }
}

struct DescriptorBudget<'a> {
    limits: &'a ResourceLimits,
    publication: &'a PublicationLimits,
    bytes: usize,
}

impl DescriptorBudget<'_> {
    fn charge(&mut self, text: &str) -> Result<()> {
        if text.len() > self.publication.string_bytes {
            return Err(limit("resource string byte limit exceeded"));
        }
        self.bytes = self
            .bytes
            .checked_add(text.len())
            .ok_or_else(|| limit("resource size overflow"))?;
        if self.bytes > self.limits.descriptor_bytes {
            return Err(limit("resource descriptor byte limit exceeded"));
        }
        Ok(())
    }
}

impl ResourcePreview {
    fn validate_and_charge(&self, budget: &mut DescriptorBudget<'_>) -> Result<()> {
        validate_resource_url(&self.url, budget.limits.url_bytes)?;
        if self.alt.trim().is_empty() {
            return Err(invalid("preview requires meaningful alternative text"));
        }
        budget.charge(&self.url)?;
        budget.charge(&self.alt)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSource {
    pub namespace: String,
    pub logical_name: String,
    pub sha256: String,
    pub record: usize,
}

/// Consumed file evidence also exists when a source contains zero records.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceInputEvidence {
    pub namespace: String,
    pub logical_name: String,
    pub sha256: String,
}
impl ResourceSource {
    pub fn input(&self) -> ResourceInputEvidence {
        ResourceInputEvidence {
            namespace: self.namespace.clone(),
            logical_name: self.logical_name.clone(),
            sha256: self.sha256.clone(),
        }
    }
}
impl ResourceInputEvidence {
    pub fn validate(&self) -> Result<()> {
        validate_source_identity(&self.namespace, &self.logical_name, &self.sha256)
    }
}
impl ResourceSource {
    pub fn validate(&self) -> Result<()> {
        validate_source_identity(&self.namespace, &self.logical_name, &self.sha256)?;
        if self.record == 0 {
            return Err(invalid("invalid logical resource source evidence"));
        }
        Ok(())
    }
}

fn validate_source_identity(namespace: &str, logical_name: &str, sha256: &str) -> Result<()> {
    if !valid_source_namespace(namespace)
        || logical_name.len() > 1024
        || !valid_logical_path(logical_name)
        || !valid_sha256(sha256)
    {
        return Err(invalid("invalid logical resource source evidence"));
    }
    Ok(())
}

pub(crate) fn valid_source_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= 128
        && namespace
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(crate) fn valid_logical_path(logical_name: &str) -> bool {
    !logical_name.contains(['\\', ':'])
        && !logical_name.chars().any(char::is_control)
        && !logical_name
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
}

pub(crate) fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceRef {
    pub id: ResourceId,
    #[serde(default)]
    pub expected_revision: Option<String>,
    #[serde(default)]
    pub expected_source_hash: Option<String>,
}
impl ResourceRef {
    pub fn new(id: ResourceId) -> Self {
        Self {
            id,
            expected_revision: None,
            expected_source_hash: None,
        }
    }
    pub fn local(id: &str) -> Result<Self> {
        Ok(Self::new(ResourceId::local(id)?))
    }
    pub fn external(id: &str) -> Result<Self> {
        Ok(Self::new(ResourceId::external(id)?))
    }
}
impl TryFrom<&crate::ContentRef> for ResourceRef {
    type Error = Diagnostic;
    fn try_from(reference: &crate::ContentRef) -> Result<Self> {
        Ok(Self {
            id: ResourceId::local(&reference.id.0)?,
            expected_revision: reference.expected_document_digest.clone(),
            expected_source_hash: reference.expected_source_hash.clone(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResourceDescriptor {
    pub schema_version: u32,
    pub id: ResourceId,
    pub origin: ResourceOrigin,
    pub kind: ResourceKind,
    pub title: String,
    pub description: Option<String>,
    pub authors: Vec<String>,
    pub topics: Vec<String>,
    pub published: Option<PublicationDate>,
    pub added: Option<PublicationDate>,
    pub capabilities: BTreeSet<ResourceCapability>,
    pub revision: String,
}

#[derive(Clone, Debug)]
pub struct ExternalRecord {
    pub resource: Arc<ExternalResource>,
    pub source: ResourceSource,
    pub revision: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DuplicateResourceTarget {
    pub first: ResourceId,
    pub second: ResourceId,
}

#[derive(Clone, Debug, Default)]
pub struct ExternalResourceCollection {
    records: Vec<ExternalRecord>,
    duplicate_targets: Vec<DuplicateResourceTarget>,
    input_sources: InputSnapshots,
}
impl ExternalResourceCollection {
    /// Combine already captured batches without copying metadata payloads.
    pub fn merge(
        batches: &[Self],
        limits: &ResourceLimits,
        publication: &PublicationLimits,
    ) -> Result<Self> {
        limits.validate()?;
        let count = batches
            .iter()
            .try_fold(0usize, |total, batch| total.checked_add(batch.len()))
            .ok_or_else(|| limit("resource count overflow"))?;
        check_record_count(count, limits)?;
        let mut capture = ExternalCapture::new(limits);
        for batch in batches {
            capture.merge_batch(batch, publication)?;
        }
        // Charge and validate even record-free input snapshots.
        capture.finish().with_input_sources(vec![], limits)
    }

    pub fn new(
        mut records: Vec<(ExternalResource, ResourceSource)>,
        limits: &ResourceLimits,
        publication: &PublicationLimits,
    ) -> Result<Self> {
        limits.validate()?;
        check_record_count(records.len(), limits)?;
        records.sort_by(|a, b| {
            (&a.0.id, &a.1.logical_name, a.1.record).cmp(&(&b.0.id, &b.1.logical_name, b.1.record))
        });
        let mut capture = ExternalCapture::new(limits);
        for (resource, source) in records {
            capture.add_record(resource, source, publication)?;
        }
        Ok(capture.finish())
    }

    pub fn records(&self) -> &[ExternalRecord] {
        &self.records
    }
    pub fn duplicate_targets(&self) -> &[DuplicateResourceTarget] {
        &self.duplicate_targets
    }
    pub fn with_input_sources(
        mut self,
        inputs: Vec<ResourceInputEvidence>,
        limits: &ResourceLimits,
    ) -> Result<Self> {
        limits.validate()?;
        if inputs.len() > limits.catalog_items {
            return Err(limit("resource source file count exceeded"));
        }
        for input in inputs {
            input.validate()?;
            insert_input_snapshot(&mut self.input_sources, input)?;
        }
        validate_input_budget(&self.input_sources, limits)?;
        Ok(self)
    }
    pub fn input_sources(&self) -> impl Iterator<Item = &ResourceInputEvidence> {
        self.input_sources.values()
    }
    pub fn len(&self) -> usize {
        self.records.len()
    }
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

fn check_record_count(count: usize, limits: &ResourceLimits) -> Result<()> {
    if count > limits.catalog_items {
        return Err(limit("external resource count exceeded"));
    }
    Ok(())
}

type InputSnapshots = BTreeMap<(String, String), ResourceInputEvidence>;

struct ExternalCapture<'a> {
    limits: &'a ResourceLimits,
    ids: BTreeMap<ResourceId, ResourceSource>,
    targets: BTreeMap<String, ResourceId>,
    charged: usize,
    collection: ExternalResourceCollection,
}

impl<'a> ExternalCapture<'a> {
    fn new(limits: &'a ResourceLimits) -> Self {
        Self {
            limits,
            ids: BTreeMap::new(),
            targets: BTreeMap::new(),
            charged: 0,
            collection: ExternalResourceCollection::default(),
        }
    }

    fn add_record(
        &mut self,
        resource: ExternalResource,
        source: ResourceSource,
        publication: &PublicationLimits,
    ) -> Result<()> {
        source.validate()?;
        insert_input_snapshot(&mut self.collection.input_sources, source.input())?;
        let resource = resource
            .normalized(self.limits, publication)
            .map_err(|mut error| {
                error.detail = format!(
                    "{} ({} record {})",
                    error.detail, source.logical_name, source.record
                )
                .into();
                error
            })?;
        let id = resource.resource_id()?;
        self.reserve_identity(&id, &source)?;
        self.capture_descriptor(&resource, &source, id)?;
        let revision = resource.revision()?;
        self.collection.records.push(ExternalRecord {
            resource: Arc::new(resource),
            source,
            revision,
        });
        Ok(())
    }

    fn merge_batch(
        &mut self,
        batch: &ExternalResourceCollection,
        publication: &PublicationLimits,
    ) -> Result<()> {
        for input in batch.input_sources.values() {
            self.merge_input(input)?;
        }
        for record in &batch.records {
            self.merge_record(record, publication)?;
        }
        Ok(())
    }

    fn merge_input(&mut self, input: &ResourceInputEvidence) -> Result<()> {
        let inputs = &mut self.collection.input_sources;
        if inputs.len() >= self.limits.catalog_items
            && !inputs.contains_key(&(input.namespace.clone(), input.logical_name.clone()))
        {
            return Err(limit("resource source file count exceeded"));
        }
        insert_input_snapshot(inputs, input.clone())
    }

    fn merge_record(
        &mut self,
        record: &ExternalRecord,
        publication: &PublicationLimits,
    ) -> Result<()> {
        let id = record.resource.resource_id()?;
        self.reserve_identity(&id, &record.source)?;
        record.source.validate()?;
        record
            .resource
            .as_ref()
            .clone()
            .normalized(self.limits, publication)?;
        self.capture_descriptor(&record.resource, &record.source, id)?;
        self.collection.records.push(record.clone());
        Ok(())
    }

    fn reserve_identity(&mut self, id: &ResourceId, source: &ResourceSource) -> Result<()> {
        if let Some(first) = self.ids.insert(id.clone(), source.clone()) {
            return Err(Diagnostic::new(
                Code::DuplicateResource,
                Stage::Resolution,
                format!(
                    "duplicate resource in {} record {} and {} record {}",
                    first.logical_name, first.record, source.logical_name, source.record,
                ),
            )
            .source(id.as_str(), None));
        }
        Ok(())
    }

    fn capture_descriptor(
        &mut self,
        resource: &ExternalResource,
        source: &ResourceSource,
        id: ResourceId,
    ) -> Result<()> {
        let bytes = crate::canonical_bytes(&(resource, source))?.len();
        self.charged = self
            .charged
            .checked_add(bytes)
            .ok_or_else(|| limit("resource size overflow"))?;
        if self.charged > self.limits.descriptor_bytes {
            return Err(limit("external descriptor collection byte limit exceeded"));
        }
        let target = validate_resource_url(&resource.url, self.limits.url_bytes)?.to_string();
        if let Some(first) = self.targets.get(&target) {
            self.collection
                .duplicate_targets
                .push(DuplicateResourceTarget {
                    first: first.clone(),
                    second: id,
                });
        } else {
            self.targets.insert(target, id);
        }
        Ok(())
    }

    fn finish(mut self) -> ExternalResourceCollection {
        self.collection
            .records
            .sort_by(|a, b| a.resource.id.cmp(&b.resource.id));
        self.collection
            .duplicate_targets
            .sort_by(|a, b| (&a.first, &a.second).cmp(&(&b.first, &b.second)));
        self.collection
    }
}

fn insert_input_snapshot(inputs: &mut InputSnapshots, input: ResourceInputEvidence) -> Result<()> {
    let key = (input.namespace.clone(), input.logical_name.clone());
    if let Some(previous) = inputs.insert(key, input.clone())
        && previous != input
    {
        return Err(invalid(
            "conflicting snapshots for one logical resource input",
        ));
    }
    Ok(())
}

fn validate_input_budget(inputs: &InputSnapshots, limits: &ResourceLimits) -> Result<()> {
    if inputs.len() > limits.catalog_items {
        return Err(limit("resource source file count exceeded"));
    }
    let mut bytes = 0usize;
    for input in inputs.values() {
        bytes = bytes
            .checked_add(crate::canonical_bytes(input)?.len())
            .ok_or_else(|| limit("resource input evidence size overflow"))?;
        if bytes > limits.descriptor_bytes {
            return Err(limit("resource input evidence byte limit exceeded"));
        }
    }
    Ok(())
}
