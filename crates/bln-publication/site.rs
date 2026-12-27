//! Multipage intentions over one catalog. No filesystem or presentation engine.
use crate::*;
use serde::{Deserialize, Serialize};
use slugify::slugify;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSpec {
    #[serde(default)]
    pub queries: QueryEvidenceTable,
    pub id: PublicationId,
    pub title: String,
    #[serde(default = "local_scope")]
    pub source_scope: ResourceQuery,
    pub entries: Vec<SiteEntrySpec>,
}
fn local_scope() -> ResourceQuery {
    ResourceQuery {
        origins_any: Some(vec![ResourceOrigin::Local]),
        ..Default::default()
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SiteEntrySpec {
    Repository {
        id: String,
    },
    Composed {
        key: String,
        route: String,
        view: PublicationSpec,
    },
    LocalDocuments {
        selection: ResourceQuery,
        prefix: String,
    },
    TagPages {
        selection: ResourceQuery,
    },
    Search {
        selection: ResourceQuery,
    },
    Redirects {
        selection: ResourceQuery,
    },
}
impl SiteSpec {
    pub fn new(id: PublicationId, title: impl Into<String>) -> Self {
        Self {
            queries: BTreeMap::new(),
            id,
            title: title.into(),
            source_scope: local_scope(),
            entries: vec![],
        }
    }
    pub fn record_selection(
        &mut self,
        selection: &ResourceSelection,
        limits: &PublicationLimits,
    ) -> Result<()> {
        record_selection(&mut self.queries, selection, limits)
    }
    pub fn add_page(
        &mut self,
        key: impl Into<String>,
        route: impl Into<String>,
        view: PublicationSpec,
    ) {
        self.entries.push(SiteEntrySpec::Composed {
            key: key.into(),
            route: route.into(),
            view,
        });
    }
    pub fn add_document_pages(&mut self, selection: ResourceQuery, prefix: impl Into<String>) {
        self.entries.push(SiteEntrySpec::LocalDocuments {
            selection,
            prefix: prefix.into(),
        });
    }
    pub fn add_tag_pages(&mut self, selection: ResourceQuery) {
        self.entries.push(SiteEntrySpec::TagPages { selection });
    }
    pub fn add_repository(&mut self, id: String) {
        self.entries.push(SiteEntrySpec::Repository { id });
    }
    pub fn add_search(&mut self, selection: ResourceQuery) {
        self.entries.push(SiteEntrySpec::Search { selection });
    }
    pub fn add_redirects(&mut self, selection: ResourceQuery) {
        self.entries.push(SiteEntrySpec::Redirects { selection });
    }
}
#[derive(Clone, Debug)]
pub enum SiteRoute {
    Repository {
        source: ResourceRef,
        page: git::Page,
    },
    Composed {
        key: String,
        assembly: Arc<PublicationAssembly>,
    },
    Document {
        source: ResourceRef,
    },
    Tag {
        label: String,
        resources: Vec<ResourceRef>,
    },
    SearchPage,
    SearchIndex {
        resources: Vec<ResourceRef>,
    },
    SearchClient,
    Redirect {
        target: String,
        source: ResourceRef,
    },
}
#[derive(Clone, Debug)]
pub struct SiteAssembly {
    source_scope_evidence: QueryEvidence,
    spec: SiteSpec,
    catalog: PublicationCatalog,
    routes: BTreeMap<String, SiteRoute>,
    source_ids: BTreeSet<ResourceId>,
    document_routes: BTreeMap<ResourceId, String>,
    composition_fingerprint: String,
}
fn fail(code: Code, detail: impl Into<String>) -> Diagnostic {
    Diagnostic::new(code, Stage::Resolution, detail)
}
pub fn validate_site_route(route: &str) -> Result<()> {
    if route.is_empty()
        || route.starts_with("static/")
        || route.starts_with("assets/")
        || route.len() > 1024
        || route.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    {
        return Err(fail(
            Code::UnsafeUrl,
            "site route must be a bounded relative path of ASCII filename segments",
        ));
    }
    Ok(())
}
fn insert(
    routes: &mut BTreeMap<String, SiteRoute>,
    folded: &mut BTreeSet<String>,
    route: String,
    value: SiteRoute,
    limit: usize,
) -> Result<()> {
    validate_site_route(&route)?;
    if routes.len() >= limit {
        return Err(fail(Code::ResourceLimit, "site route count exceeded"));
    }
    if !folded.insert(route.to_ascii_lowercase()) {
        return Err(fail(
            Code::OutputConflict,
            format!("duplicate site route '{route}'"),
        ));
    }
    routes.insert(route, value);
    Ok(())
}
fn document_route(catalog: &PublicationCatalog, id: &ResourceId, prefix: &str) -> Result<String> {
    validate_site_route(prefix)?;
    let entry = catalog.get(id)?;
    let document = entry.handle().try_local_document()?;
    let route = berlin_content::document_route(document)
        .map_err(|e| fail(Code::InvalidSource, e.to_string()))?;
    Ok(format!(
        "{prefix}/{}",
        route
            .strip_prefix("notes/")
            .expect("canonical document route")
    ))
}
fn previous_routes(
    catalog: &PublicationCatalog,
    id: &ResourceId,
    prefix: &str,
) -> Result<Vec<String>> {
    let entry = catalog.get(id)?;
    let doc = entry.handle().try_local_document()?;
    if !doc.metadata.previous_slugs.is_empty() && doc.metadata.slug.is_none() {
        return Err(fail(
            Code::InvalidSource,
            "previous slugs require an explicit current slug",
        ));
    }
    doc.metadata
        .previous_slugs
        .iter()
        .map(|slug| {
            berlin_content::validated_document_slug(doc, slug)
                .map_err(|e| fail(Code::InvalidSource, e.to_string()))?;
            Ok(format!("{prefix}/{slug}.html"))
        })
        .collect()
}
fn validate_site_scope(spec: &SiteSpec, catalog: &PublicationCatalog) -> Result<()> {
    validate_query_evidence(&spec.queries, catalog)?;
    if spec.id.0.trim().is_empty() || spec.id.0.chars().any(char::is_control) {
        return Err(fail(Code::InvalidIdentifier, "site requires a stable ID"));
    }
    let limits = catalog.limits();
    let string_limit = limits.string_bytes;
    if spec.title.trim().is_empty()
        || spec.title.len().max(spec.id.0.len()) > string_limit
        || spec.entries.len() > limits.occurrences
    {
        return Err(fail(
            Code::ResourceLimit,
            "site title, identity or entry count exceeded",
        ));
    }
    check_query_work(spec, catalog)
}

fn check_query_work(spec: &SiteSpec, catalog: &PublicationCatalog) -> Result<()> {
    let query_count = 1 + spec
        .entries
        .iter()
        .filter(|entry| !matches!(entry, SiteEntrySpec::Composed { .. }))
        .count();
    if query_count
        .checked_mul(catalog.len().max(1))
        .is_none_or(|work| work > catalog.options().resource_limits.query_work)
    {
        return Err(fail(
            Code::ResourceLimit,
            "cumulative site query work exceeded",
        ));
    }
    Ok(())
}

fn site_property_bytes(spec: &SiteSpec, catalog: &PublicationCatalog) -> Result<usize> {
    let limits = catalog.limits();
    let mut total = spec.id.0.len().saturating_add(spec.title.len());
    for entry in &spec.entries {
        let bytes = entry_property_bytes(entry, catalog)?;
        total = total
            .checked_add(bytes)
            .ok_or_else(|| fail(Code::ResourceLimit, "site property size overflow"))?;
        if total > limits.property_bytes {
            return Err(fail(
                Code::ResourceLimit,
                "cumulative site property byte limit exceeded",
            ));
        }
    }
    Ok(total)
}

fn entry_property_bytes(entry: &SiteEntrySpec, catalog: &PublicationCatalog) -> Result<usize> {
    match entry {
        SiteEntrySpec::Repository { id } => Ok(id.len()),
        SiteEntrySpec::Composed { key, route, view } => {
            composed_page_bytes(key, route, view, catalog.limits())
        }
        SiteEntrySpec::LocalDocuments { selection, prefix } => {
            validate_site_route(prefix)?;
            selection_bytes(selection, catalog)
        }
        SiteEntrySpec::TagPages { selection }
        | SiteEntrySpec::Search { selection }
        | SiteEntrySpec::Redirects { selection } => selection_bytes(selection, catalog),
    }
}

fn selection_bytes(selection: &ResourceQuery, catalog: &PublicationCatalog) -> Result<usize> {
    Ok(crate::canonical_bytes(&selection.normalized(catalog)?)?.len())
}

fn composed_page_bytes(
    key: &str,
    route: &str,
    view: &PublicationSpec,
    limits: &PublicationLimits,
) -> Result<usize> {
    if key.len() > limits.string_bytes {
        return Err(fail(
            Code::ResourceLimit,
            "site page key byte limit exceeded",
        ));
    }
    validate_site_route(route)?;
    view.occurrences(limits)?;
    Ok(view
        .root
        .measure(limits)?
        .1
        .saturating_add(key.len())
        .saturating_add(route.len())
        .saturating_add(view.metadata.id.0.len())
        .saturating_add(view.metadata.title.len())
        .saturating_add(view.metadata.description.as_ref().map_or(0, String::len)))
}

struct RoutePlan<'a> {
    catalog: &'a PublicationCatalog,
    routes: BTreeMap<String, SiteRoute>,
    folded_routes: BTreeSet<String>,
    page_keys: BTreeSet<String>,
    document_routes: BTreeMap<ResourceId, String>,
    placements: usize,
    generated_references: usize,
    selected: Vec<(String, String)>,
}

impl<'a> RoutePlan<'a> {
    fn new(catalog: &'a PublicationCatalog) -> Self {
        Self {
            catalog,
            routes: BTreeMap::new(),
            folded_routes: BTreeSet::new(),
            page_keys: BTreeSet::new(),
            document_routes: BTreeMap::new(),
            placements: 0,
            generated_references: 0,
            selected: Vec::new(),
        }
    }

    fn insert(&mut self, route: String, value: SiteRoute) -> Result<()> {
        insert(
            &mut self.routes,
            &mut self.folded_routes,
            route,
            value,
            self.catalog.limits().occurrences,
        )
    }

    fn resolve_source_pages(
        &mut self,
        spec: &mut SiteSpec,
        source_ids: &BTreeSet<ResourceId>,
        registry: &ComponentRegistry,
    ) -> Result<()> {
        // Source-page routes are available to generated pages regardless of declaration order.
        for entry in &mut spec.entries {
            match entry {
                SiteEntrySpec::Composed { key, route, view } => {
                    self.add_composed(key, route, view, registry)?
                }
                SiteEntrySpec::Repository { id } => self.mount_repository(id)?,
                SiteEntrySpec::LocalDocuments { selection, prefix } => {
                    self.add_document_selection(selection, prefix, source_ids, &mut spec.queries)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn mount_repository(&mut self, id: &str) -> Result<()> {
        let catalog = self.catalog;
        let repo = catalog.repository(id)?;
        let source = ResourceRef::new(ResourceId::git(id)?);
        git::pages(repo, |page| {
            self.insert(
                git::route(repo, &page),
                SiteRoute::Repository {
                    source: source.clone(),
                    page,
                },
            )
        })
    }

    fn check_references(&self, source_ids: &BTreeSet<ResourceId>) -> Result<()> {
        self.check_local_links(source_ids)?;
        self.check_citations()
    }

    fn check_citations(&self) -> Result<()> {
        for citation in self.catalog.citations() {
            if !self
                .document_routes
                .contains_key(&ResourceId::local(&citation.document)?)
            {
                continue;
            }
            let repo = self.catalog.repository(&citation.repository)?;
            let target = git::file_route(repo, &citation.commit, &citation.path);
            let expected = ResourceId::git(&citation.repository)?;
            if !matches!(
                self.routes.get(&target),
                Some(SiteRoute::Repository {
                    source, page: git::Page::File { commit, path }
                }) if source.id == expected && commit == &citation.commit && path == &citation.path
            ) {
                return Err(fail(
                    Code::UnresolvedReference,
                    "cited repository must be mounted in this site",
                )
                .source(&citation.document, Some(&citation.anchor)));
            }
        }
        Ok(())
    }

    fn add_document_selection(
        &mut self,
        selection: &mut ResourceQuery,
        prefix: &str,
        source_ids: &BTreeSet<ResourceId>,
        queries: &mut QueryEvidenceTable,
    ) -> Result<()> {
        let result = self.select_pages(selection, queries)?;
        result.local_documents()?;
        self.add_document_pages(result.ids(), prefix, source_ids)
    }

    fn add_composed(
        &mut self,
        key: &str,
        route: &str,
        view: &mut PublicationSpec,
        registry: &ComponentRegistry,
    ) -> Result<()> {
        self.reserve_page(key, route)?;
        let assembly = PublicationAssembly::resolve(view, self.catalog.clone(), registry)?;
        self.placements = self
            .placements
            .checked_add(assembly.placements().len())
            .ok_or_else(|| fail(Code::ResourceLimit, "site occurrence overflow"))?;
        if self.placements > self.catalog.limits().occurrences {
            return Err(fail(
                Code::ResourceLimit,
                "cumulative site occurrences exceeded",
            ));
        }
        *view = assembly.spec().clone();
        self.selected
            .push((key.into(), assembly.composition_fingerprint().to_owned()));
        self.insert(
            route.into(),
            SiteRoute::Composed {
                key: key.into(),
                assembly: Arc::new(assembly),
            },
        )
    }

    fn reserve_page(&mut self, key: &str, route: &str) -> Result<()> {
        if key.is_empty()
            || key.len() > self.catalog.limits().string_bytes
            || !self.page_keys.insert(key.into())
        {
            return Err(fail(
                Code::DuplicateOccurrenceKey,
                "site page keys must be bounded and unique",
            ));
        }
        if !route.ends_with(".html") {
            return Err(fail(
                Code::UnsafeUrl,
                "composed page route must end in .html",
            ));
        }
        Ok(())
    }

    fn add_document_pages(
        &mut self,
        ids: &[ResourceId],
        prefix: &str,
        source_ids: &BTreeSet<ResourceId>,
    ) -> Result<()> {
        for id in ids {
            if !source_ids.contains(id) {
                return Err(fail(
                    Code::InvalidSource,
                    "document page is outside declared source scope",
                ));
            }
            let route = document_route(self.catalog, id, prefix)?;
            self.insert(
                route.clone(),
                SiteRoute::Document {
                    source: ResourceRef::new(id.clone()),
                },
            )?;
            if self.document_routes.insert(id.clone(), route).is_some() {
                return Err(fail(
                    Code::OutputConflict,
                    "local document has multiple source page routes",
                ));
            }
        }
        Ok(())
    }

    fn check_local_links(&self, source_ids: &BTreeSet<ResourceId>) -> Result<()> {
        for id in source_ids {
            let document = self.catalog.get(id)?.handle().try_local_document()?;
            for reference in document.references() {
                let target = ResourceId::local(&reference.link.target.0)?;
                self.check_local_link(&target)?;
            }
        }
        Ok(())
    }

    fn check_local_link(&self, target: &ResourceId) -> Result<()> {
        let entry = self.catalog.get(target).map_err(|_| {
            fail(
                Code::UnresolvedReference,
                "local link target is not an eligible source",
            )
        })?;
        if !self.document_routes.contains_key(target) && entry.original_url().is_none() {
            return Err(fail(
                Code::UnresolvedReference,
                "unrendered local link requires an original URL mapping",
            ));
        }
        Ok(())
    }

    fn resolve_generated_pages(&mut self, spec: &mut SiteSpec) -> Result<()> {
        for entry in &mut spec.entries {
            self.add_generated_pages(entry, &mut spec.queries)?;
        }
        Ok(())
    }

    fn add_generated_pages(
        &mut self,
        entry: &mut SiteEntrySpec,
        queries: &mut QueryEvidenceTable,
    ) -> Result<()> {
        match entry {
            SiteEntrySpec::TagPages { selection } => {
                self.add_tags(&self.select_pages(selection, queries)?)
            }
            SiteEntrySpec::Search { selection } => {
                self.add_search(&self.select_pages(selection, queries)?)
            }
            SiteEntrySpec::Redirects { selection } => {
                self.add_redirects(&self.select_pages(selection, queries)?)
            }
            _ => Ok(()),
        }
    }

    fn select_pages(
        &self,
        selection: &mut ResourceQuery,
        queries: &mut QueryEvidenceTable,
    ) -> Result<ResourceSelection> {
        let result = self.catalog.select(selection)?;
        record_selection(queries, &result, self.catalog.limits())?;
        *selection = result.query().clone();
        Ok(result)
    }

    fn charge_generated_references(&mut self, count: usize) -> Result<()> {
        self.generated_references = self
            .generated_references
            .checked_add(count)
            .ok_or_else(|| fail(Code::ResourceLimit, "site generated reference overflow"))?;
        if self.generated_references > self.catalog.limits().occurrences {
            return Err(fail(
                Code::ResourceLimit,
                "site generated reference limit exceeded",
            ));
        }
        Ok(())
    }

    fn add_tags(&mut self, result: &ResourceSelection) -> Result<()> {
        let mut tags = BTreeMap::<String, (String, Vec<ResourceRef>)>::new();
        for source in result.iter() {
            for tag in &source.descriptor().topics {
                self.charge_generated_references(1)?;
                let group = tags
                    .entry(topic_key(tag)?)
                    .or_insert_with(|| (tag.clone(), vec![]));
                group.1.push(source.reference());
            }
        }
        for (_, (label, resources)) in tags {
            self.insert_tag(label, resources)?;
        }
        Ok(())
    }

    fn insert_tag(&mut self, label: String, resources: Vec<ResourceRef>) -> Result<()> {
        let slug = slugify!(&label);
        if slug.is_empty() {
            return Err(fail(Code::UnsafeUrl, "tag cannot produce a route"));
        }
        self.insert(
            format!("tags/{slug}.html"),
            SiteRoute::Tag { label, resources },
        )
    }

    fn add_search(&mut self, result: &ResourceSelection) -> Result<()> {
        self.charge_generated_references(result.len())?;
        self.insert("search.html".into(), SiteRoute::SearchPage)?;
        self.insert(
            "search/index.json".into(),
            SiteRoute::SearchIndex {
                resources: result.ids().iter().cloned().map(ResourceRef::new).collect(),
            },
        )?;
        self.insert("search/client.js".into(), SiteRoute::SearchClient)
    }

    fn add_redirects(&mut self, result: &ResourceSelection) -> Result<()> {
        result.local_documents()?;
        for id in result.ids() {
            self.add_document_redirects(id)?;
        }
        Ok(())
    }

    fn add_document_redirects(&mut self, id: &ResourceId) -> Result<()> {
        let target = self.document_routes.get(id).cloned().ok_or_else(|| {
            fail(
                Code::InvalidSource,
                "redirect target requires a generated local document page",
            )
        })?;
        let (prefix, _) = target.rsplit_once('/').expect("document page prefix");
        for route in previous_routes(self.catalog, id, prefix)? {
            self.insert(
                route,
                SiteRoute::Redirect {
                    target: target.clone(),
                    source: ResourceRef::new(id.clone()),
                },
            )?;
        }
        Ok(())
    }

    fn validate_limits(&self, spec: &SiteSpec, property_bytes: usize) -> Result<()> {
        if !self.routes.contains_key("index.html") {
            return Err(fail(
                Code::InvalidProperty,
                "site requires an explicit index.html page",
            ));
        }
        let limits = self.catalog.limits();
        if property_bytes.saturating_add(query_evidence_bytes(&spec.queries, limits)?)
            > limits.property_bytes
        {
            return Err(fail(
                Code::ResourceLimit,
                "site properties and query evidence exceed byte limit",
            ));
        }
        self.check_retained_selection()
    }

    fn check_retained_selection(&self) -> Result<()> {
        // Bounds apply across repeated generation intentions, not just each query.
        let generated = self.routes.values().try_fold(0usize, |total, route| {
            let count = match route {
                SiteRoute::Tag { resources, .. } | SiteRoute::SearchIndex { resources } => {
                    resources.len()
                }
                _ => 1,
            };
            total
                .checked_add(count)
                .ok_or_else(|| fail(Code::ResourceLimit, "site retained selection overflow"))
        })?;
        if generated > self.catalog.limits().occurrences {
            return Err(fail(
                Code::ResourceLimit,
                "site retained selection limit exceeded",
            ));
        }
        Ok(())
    }

    fn fingerprint(&self, spec: &SiteSpec) -> Result<String> {
        let consumed = self.consumed_ids();
        let revisions = consumed
            .iter()
            .map(|id| {
                self.catalog
                    .get(id)
                    .map(|entry| (id, &entry.descriptor().revision))
            })
            .collect::<Result<Vec<_>>>()?;
        fingerprint(
            "resource-site-composition/v1",
            &(spec, &self.selected, revisions),
        )
    }

    fn consumed_ids(&self) -> BTreeSet<ResourceId> {
        let mut consumed = BTreeSet::new();
        for route in self.routes.values() {
            match route {
                SiteRoute::Tag { resources, .. } | SiteRoute::SearchIndex { resources } => {
                    consumed.extend(resources.iter().map(|reference| reference.id.clone()));
                }
                SiteRoute::Repository { source, .. }
                | SiteRoute::Document { source }
                | SiteRoute::Redirect { source, .. } => {
                    consumed.insert(source.id.clone());
                }
                SiteRoute::Composed { assembly, .. } => {
                    consumed.extend(
                        assembly
                            .sources()
                            .iter()
                            .map(|revision| revision.id.clone()),
                    );
                }
                _ => {}
            }
        }
        consumed
    }
}

impl SiteAssembly {
    pub fn resolve(
        spec: &SiteSpec,
        catalog: PublicationCatalog,
        registry: &ComponentRegistry,
    ) -> Result<Self> {
        validate_site_scope(spec, &catalog)?;
        let scope = catalog.select(&spec.source_scope)?;
        scope.local_documents()?;
        let source_ids = scope.ids().iter().cloned().collect();
        let property_bytes = site_property_bytes(spec, &catalog)?;
        let mut spec = spec.clone();
        spec.source_scope = scope.query().clone();

        let mut plan = RoutePlan::new(&catalog);
        plan.resolve_source_pages(&mut spec, &source_ids, registry)?;
        plan.check_references(&source_ids)?;
        plan.resolve_generated_pages(&mut spec)?;
        plan.validate_limits(&spec, property_bytes)?;
        let composition_fingerprint = plan.fingerprint(&spec)?;
        Ok(Self {
            source_scope_evidence: scope.evidence(),
            spec,
            routes: plan.routes,
            source_ids,
            document_routes: plan.document_routes,
            catalog,
            composition_fingerprint,
        })
    }
    pub fn spec(&self) -> &SiteSpec {
        &self.spec
    }
    pub fn source_scope_evidence(&self) -> &QueryEvidence {
        &self.source_scope_evidence
    }
    pub fn catalog(&self) -> &PublicationCatalog {
        &self.catalog
    }
    pub fn routes(&self) -> &BTreeMap<String, SiteRoute> {
        &self.routes
    }
    pub fn source_ids(&self) -> &BTreeSet<ResourceId> {
        &self.source_ids
    }
    pub fn document_routes(&self) -> &BTreeMap<ResourceId, String> {
        &self.document_routes
    }
    pub fn composition_fingerprint(&self) -> &str {
        &self.composition_fingerprint
    }
}

#[derive(Clone, Debug)]
pub enum ComposedArtifact {
    Single(Arc<PublicationAssembly>),
    Site(Arc<SiteAssembly>),
}
impl ComposedArtifact {
    pub fn single(&self) -> Result<&PublicationAssembly> {
        match self {
            Self::Single(value) => Ok(value),
            Self::Site(_) => Err(fail(
                Code::UnsupportedChannelFeature,
                "text output requires one explicit composition, not a multipage site",
            )),
        }
    }
    pub fn catalog(&self) -> &PublicationCatalog {
        match self {
            Self::Single(value) => value.catalog(),
            Self::Site(value) => value.catalog(),
        }
    }
}
