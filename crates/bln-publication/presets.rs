//! Reusable compositions over the same catalog, component contracts and assemblies
//! as custom Rust/Rhai composers. No filesystem reads or presentation logic.
use crate::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "preset",
    content = "options",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum StandardComposition {
    Notebook(Box<NotebookConfig>),
    Repository(String),
    ArticleDraft(Box<ArticleDraftConfig>),
}
impl StandardComposition {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Notebook(_) => "notebook",
            Self::Repository(_) => "repository_site",
            Self::ArticleDraft(_) => "article_draft",
        }
    }
    pub fn resolve(
        &self,
        catalog: PublicationCatalog,
        registry: &ComponentRegistry,
    ) -> Result<ComposedArtifact> {
        encoded_size(self, catalog.limits().property_bytes)?;
        let site = match self {
            Self::Repository(id) => repository_site(id),
            Self::Notebook(config) => config.compose(&catalog)?,
            Self::ArticleDraft(config) => {
                let spec = config.compose(&catalog)?;
                let publication = PublicationAssembly::resolve(&spec, catalog, registry)?;
                return Ok(ComposedArtifact::Single(Arc::new(publication)));
            }
        };
        let assembly = SiteAssembly::resolve(&site, catalog, registry)?;
        Ok(ComposedArtifact::Site(Arc::new(assembly)))
    }
}

fn repository_site(id: &str) -> SiteSpec {
    let mut site = SiteSpec::new(PublicationId(id.into()), id);
    site.add_repository(id.into());
    site.add_document_pages(site.source_scope.clone(), "notes");
    site.add_search(ResourceQuery {
        origins_any: Some(vec![ResourceOrigin::Local, ResourceOrigin::Git]),
        ..Default::default()
    });
    site
}

/// Defaults cover a notebook's ordinary routes. Optional pages hold short
/// introductions; substantial custom page content belongs in source/template files.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotebookConfig {
    pub id: String,
    pub title: String,
    pub home_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home_limit: Option<usize>,
    pub documents: ResourceQuery,
    pub reading: ResourceQuery,
    pub document_prefix: String,
    pub notes_route: String,
    pub reading_route: String,
    pub pages: Vec<NotebookPage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotebookPage {
    pub id: String,
    pub route: String,
    pub title: String,
    #[serde(default)]
    pub introduction: String,
}
fn local_documents() -> ResourceQuery {
    ResourceQuery {
        origins_any: Some(vec![ResourceOrigin::Local]),
        order: ResourceOrder::PublishedDesc,
        ..Default::default()
    }
}
impl Default for NotebookConfig {
    fn default() -> Self {
        Self {
            id: "notebook".into(),
            title: "Notebook".into(),
            home_title: "Notebook".into(),
            home_limit: None,
            documents: local_documents(),
            reading: ResourceQuery {
                origins_any: Some(vec![ResourceOrigin::External]),
                order: ResourceOrder::AddedDesc,
                ..Default::default()
            },
            document_prefix: "notes".into(),
            notes_route: "notes.html".into(),
            reading_route: "feed.html".into(),
            pages: vec![],
            repositories: vec![],
        }
    }
}
fn invalid(detail: &str) -> Diagnostic {
    Diagnostic::new(Code::InvalidProperty, Stage::Construction, detail)
}
fn introduction(text: impl Into<String>) -> ComponentCall {
    Introduction { text: text.into() }.into_call()
}
fn publication(id: &str, title: &str, body: Vec<ComponentCall>) -> Result<PublicationSpec> {
    PublicationSpec::new(
        PublicationMetadata {
            id: PublicationId(id.into()),
            title: title.into(),
            description: None,
        },
        Portfolio {}.into_call().with_body(ViewFragment(body)),
    )
}
fn section(title: &str, body: Vec<ComponentCall>) -> ComponentCall {
    Section {
        title: title.into(),
    }
    .into_call()
    .with_body(ViewFragment(body))
}
fn featured(selection: &ResourceSelection) -> Vec<ComponentCall> {
    selection
        .iter()
        .map(|entry| {
            FeaturedWork {
                source: entry.reference(),
                annotation: None,
            }
            .into_call()
        })
        .collect()
}
fn reading_list(title: &str, selection: &ResourceSelection) -> ComponentCall {
    let mut result = ReadingList {
        title: Some(title.into()),
        intro: None,
    }
    .into_call();
    result.slots.insert(
        "items".into(),
        ViewFragment(
            selection
                .iter()
                .map(|entry| {
                    ResourceCard {
                        resource: entry.reference(),
                        annotation: None,
                        presentation: None,
                    }
                    .into_call()
                })
                .collect(),
        ),
    );
    result
}
impl NotebookConfig {
    pub fn compose(&self, catalog: &PublicationCatalog) -> Result<SiteSpec> {
        self.validate(catalog)?;
        let sources = NotebookSources::capture(self, catalog)?;
        let guides = sources
            .authored
            .iter()
            .filter(|entry| entry.descriptor().kind.as_str() == "guide")
            .map(ResourceEntry::reference)
            .collect::<Vec<_>>();
        self.validate_expansion(&sources, !guides.is_empty(), catalog.limits().occurrences)?;
        let mut result = SiteSpec::new(PublicationId(self.id.clone()), self.title.clone());
        sources.record(&mut result, catalog.limits())?;
        self.add_pages(&mut result, &sources, &guides)?;
        for id in &self.repositories {
            result.add_repository(id.clone());
        }
        result.add_document_pages(sources.authored.query().clone(), &self.document_prefix);
        result.add_tag_pages(sources.all.query().clone());
        result.add_search(sources.all.query().clone());
        result.add_redirects(sources.authored.query().clone());
        Ok(result)
    }
}

impl NotebookConfig {
    fn validate(&self, catalog: &PublicationCatalog) -> Result<()> {
        self.validate_fields(catalog.limits())?;
        self.validate_work(catalog)?;
        for page in &self.pages {
            validate_site_route(&page.route)?;
        }
        validate_site_route(&self.notes_route)?;
        validate_site_route(&self.reading_route)?;
        validate_site_route(&format!("{}/example.html", self.document_prefix))
    }

    fn validate_fields(&self, limits: &crate::PublicationLimits) -> Result<()> {
        encoded_size(self, limits.property_bytes)?;
        if self.home_limit == Some(0) {
            return Err(invalid("home_limit must be greater than zero"));
        }
        let strings = [
            &self.id,
            &self.title,
            &self.home_title,
            &self.document_prefix,
            &self.notes_route,
            &self.reading_route,
        ]
        .into_iter()
        .chain(
            self.pages
                .iter()
                .flat_map(|page| [&page.id, &page.route, &page.title, &page.introduction]),
        );
        if strings
            .into_iter()
            .any(|value| value.len() > limits.string_bytes)
        {
            return Err(Diagnostic::new(
                Code::ResourceLimit,
                Stage::Construction,
                "notebook configuration string budget exceeded",
            ));
        }
        Ok(())
    }

    fn validate_work(&self, catalog: &PublicationCatalog) -> Result<()> {
        let limits = catalog.limits();
        if self.pages.len().saturating_add(5) > limits.occurrences
            || catalog
                .len()
                .max(1)
                .checked_mul(3 + usize::from(self.home_limit.is_some()))
                .is_none_or(|n| n > catalog.options().resource_limits.query_work)
        {
            return Err(Diagnostic::new(
                Code::ResourceLimit,
                Stage::Construction,
                "notebook page or query work budget exceeded",
            ));
        }
        Ok(())
    }

    fn validate_expansion(
        &self,
        sources: &NotebookSources,
        has_guides: bool,
        limit: usize,
    ) -> Result<()> {
        // Bound expansion before constructing repeated card trees. Assemblies
        // subsequently enforce exact cumulative nodes, properties and routes.
        let nodes = sources
            .authored
            .len()
            .saturating_add(sources.home().len())
            .saturating_add(sources.reading.len().saturating_mul(2))
            .saturating_add(self.pages.len().saturating_mul(2))
            .saturating_add(16)
            .saturating_add(usize::from(has_guides));
        if nodes > limit {
            return Err(Diagnostic::new(
                Code::ResourceLimit,
                Stage::Construction,
                "notebook component expansion exceeds occurrence budget",
            ));
        }
        Ok(())
    }

    fn add_pages(
        &self,
        result: &mut SiteSpec,
        sources: &NotebookSources,
        guides: &[ResourceRef],
    ) -> Result<()> {
        result.add_page("home", "index.html", self.home_page(sources, guides)?);
        result.add_page(
            "notes",
            &self.notes_route,
            notes_page(&sources.authored, guides)?,
        );
        result.add_page(
            "reading",
            &self.reading_route,
            reading_page(&sources.reading)?,
        );
        for page in &self.pages {
            result.add_page(
                &page.id,
                &page.route,
                publication(
                    &page.id,
                    &page.title,
                    vec![introduction(&page.introduction)],
                )?,
            );
        }
        Ok(())
    }

    fn home_page(
        &self,
        sources: &NotebookSources,
        guides: &[ResourceRef],
    ) -> Result<PublicationSpec> {
        let mut home = Vec::new();
        let home_authored = sources.home();
        if !guides.is_empty() {
            home.push(guide_links(guides));
        }
        if !home_authored.is_empty() {
            home.push(section("From the notebook", featured(home_authored)));
        }
        home.push(
            RelatedWork {
                sources: sources
                    .all
                    .iter()
                    .filter(|entry| entry.descriptor().origin != ResourceOrigin::Git)
                    .map(ResourceEntry::reference)
                    .collect(),
                title: Some("Follow a thread".into()),
            }
            .into_call(),
        );
        if !sources.reading.is_empty() {
            home.push(reading_list("Worth keeping.", &sources.reading));
        }
        publication("home", &self.home_title, home)
    }
}

struct NotebookSources {
    authored: ResourceSelection,
    home_selection: Option<ResourceSelection>,
    reading: ResourceSelection,
    all: ResourceSelection,
}

impl NotebookSources {
    fn capture(config: &NotebookConfig, catalog: &PublicationCatalog) -> Result<Self> {
        let authored = catalog.select(&config.documents)?;
        authored.local_documents()?;
        let home_selection = config
            .home_limit
            .map(|limit| {
                let mut query = config.documents.clone();
                query.limit = Some(query.limit.map_or(limit, |existing| existing.min(limit)));
                catalog.select(&query)
            })
            .transpose()?;
        let reading = catalog.select(&config.reading)?;
        let all = catalog.select(&ResourceQuery {
            order: ResourceOrder::IdAsc,
            ..Default::default()
        })?;
        Ok(Self {
            authored,
            home_selection,
            reading,
            all,
        })
    }

    fn home(&self) -> &ResourceSelection {
        self.home_selection.as_ref().unwrap_or(&self.authored)
    }

    fn record(&self, site: &mut SiteSpec, limits: &crate::PublicationLimits) -> Result<()> {
        for selected in [&self.authored, &self.reading, &self.all]
            .into_iter()
            .chain(self.home_selection.iter())
        {
            site.record_selection(selected, limits)?;
        }
        Ok(())
    }
}

fn notes_page(authored: &ResourceSelection, guides: &[ResourceRef]) -> Result<PublicationSpec> {
    let mut notes = vec![];
    if !guides.is_empty() {
        notes.push(guide_links(guides));
    }
    notes.push(if authored.is_empty() {
        introduction("The first notes are taking shape.")
    } else {
        section("Notes", featured(authored))
    });
    publication("notes", "Notes", notes)
}

fn reading_page(reading: &ResourceSelection) -> Result<PublicationSpec> {
    let saved = if reading.is_empty() {
        introduction("No saved references yet.")
    } else {
        reading_list("Reading", reading)
    };
    publication("reading", "Reading", vec![saved])
}

fn guide_links(guides: &[ResourceRef]) -> ComponentCall {
    RelatedWork {
        sources: guides.to_vec(),
        title: Some("Start here".into()),
    }
    .into_call()
}

/// A summary/link placement, not a conversion of an entire article to text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArticleDraftConfig {
    pub selection: ResourceQuery,
}
impl Default for ArticleDraftConfig {
    fn default() -> Self {
        Self {
            selection: ResourceQuery {
                limit: Some(1),
                ..local_documents()
            },
        }
    }
}
impl ArticleDraftConfig {
    pub fn compose(&self, catalog: &PublicationCatalog) -> Result<PublicationSpec> {
        encoded_size(self, catalog.limits().property_bytes)?;
        let selected = catalog.select(&self.selection)?;
        selected.local_documents()?;
        if selected.len() != 1 {
            return Err(invalid("article_draft requires exactly one local document"));
        }
        let entry = selected.iter().next().expect("one checked result");
        let mut result = publication(
            "linkedin-draft",
            &entry.descriptor().title,
            featured(&selected),
        )?;
        record_selection(&mut result.queries, &selected, catalog.limits())?;
        Ok(result)
    }
}
