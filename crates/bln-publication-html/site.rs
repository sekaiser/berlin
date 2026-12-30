//! HTML projection for explicit site intentions. Source documents remain borrowed.
use super::*;
use crate::git as browser;
use berlin_document::{Block, Document, plain_text};
use berlin_publication::git::{self, Page};

#[path = "rss.rs"]
mod rss;
pub const RSS_PATH: &str = "rss.xml";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SiteHtmlOptions {
    pub rss: bool,
    pub description: Option<String>,
    pub github: Option<String>,
    pub linkedin: Option<String>,
    pub twitter: Option<String>,
    pub discussion: Option<DiscussionSettings>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscussionSettings {
    pub repo: String,
    pub repo_id: String,
    pub category: String,
    pub category_id: String,
    pub theme: Option<String>,
}
#[derive(Serialize)]
pub struct SiteManifest {
    pub schema_version: u32,
    pub site_id: PublicationId,
    pub catalog_digest: String,
    pub queries: QueryEvidenceTable,
    pub source_scope: QueryEvidence,
    pub catalog_inputs: Vec<ResourceInputEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputEvidence>,
    pub composition_fingerprint: String,
    pub render_input_fingerprint: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<git::Evidence>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<git::Citation>,
    pub routes: Vec<String>,
    pub pages: BTreeMap<String, PublicationManifest>,
    pub render_inputs: BTreeMap<String, String>,
}
pub struct HtmlSite {
    pub files: BTreeMap<String, Vec<u8>>,
    pub stylesheets: BTreeSet<String>,
    pub manifest: SiteManifest,
}
#[derive(Clone, Serialize)]
struct Backlink {
    source_id: String,
    title: String,
    path: String,
    excerpt: String,
}
fn failure(code: Code, detail: impl Into<String>) -> Diagnostic {
    error(code, detail)
}

impl PublicationHtmlRenderer {
    pub fn render_site(
        &self,
        assembly: &SiteAssembly,
        registry: &ComponentRegistry,
        site: &PublicationSite,
        options: &SiteHtmlOptions,
    ) -> Result<HtmlSite> {
        let input = SiteRenderInput::resolve(assembly, registry, site, options)?;
        let mut output = SiteRenderOutput::new();
        input.render_feed(&mut output)?;
        for (route, intention) in assembly.routes() {
            let bytes = input.render_route(self, route, intention, &mut output)?;
            let limits = assembly.catalog().limits();
            if matches!(intention, SiteRoute::Repository { .. }) {
                output.install_repository(route, bytes, limits)?;
            } else {
                output.install(route, bytes, limits)?;
            }
        }
        output.finish(self, &input)
    }
    fn owned_page(
        &self,
        template: &str,
        body: Option<String>,
        mut context: Context,
        limits: &PublicationLimits,
    ) -> Result<String> {
        crate::audit::audit(&self.tera, template)
            .map_err(|e| template_error(Code::TemplateContextFailure, template, e))?;
        let store = Arc::new(Mutex::new(SlotStore::new(limits.fragment_bytes)));
        if let Some(body) = body {
            store_slot(&store, "page", "body", body)?;
        }
        let mut tera = self.tera.clone();
        tera.register_function("render_slot", SlotBridge(store.clone()));
        context.insert("view", &json!({"id":"page","heading_level":1}));
        render_template(&tera, template, &context, &store, "page", limits)
    }
}
struct SiteRenderInput<'a> {
    assembly: &'a SiteAssembly,
    registry: &'a ComponentRegistry,
    site: &'a PublicationSite,
    options: &'a SiteHtmlOptions,
    mount: url::Url,
    local_urls: BTreeMap<ResourceId, String>,
    semantic: SemanticRenderer,
    backlinks: BTreeMap<ResourceId, Vec<Backlink>>,
    source_links: BTreeMap<String, Vec<browser::Backlink>>,
}

impl<'a> SiteRenderInput<'a> {
    fn resolve(
        assembly: &'a SiteAssembly,
        registry: &'a ComponentRegistry,
        site: &'a PublicationSite,
        options: &'a SiteHtmlOptions,
    ) -> Result<Self> {
        let mount = mount_url(
            &site
                .url
                .parse()
                .map_err(|e| failure(Code::UnsafeUrl, format!("destination URL: {e}")))?,
        )?;
        let catalog = assembly.catalog();
        validate_options(catalog, options)?;
        let local_urls = site_urls(assembly, &mount)?;
        let semantic = SemanticRenderer::default()
            .with_git_mount(mount.as_str())
            .with_document_routes(semantic_routes(catalog, &local_urls));
        let backlinks = collect_backlinks(assembly, &mount)?;
        Ok(Self {
            assembly,
            registry,
            site,
            options,
            mount: mount.clone(),
            local_urls,
            source_links: source_links(assembly, &mount)?,
            semantic,
            backlinks,
        })
    }

    fn render_feed(&self, output: &mut SiteRenderOutput) -> Result<()> {
        if !self.options.rss {
            return Ok(());
        }
        if self.assembly.routes().keys().any(|route| {
            let route = route.to_ascii_lowercase();
            route == RSS_PATH || route.starts_with("rss.xml/")
        }) {
            return Err(failure(
                Code::OutputConflict,
                "RSS path conflicts with a site route",
            ));
        }
        let bytes = rss::render(self.assembly, self.site, self.options, &self.mount)?;
        output.install(RSS_PATH, bytes, self.assembly.catalog().limits())
    }

    fn render_route(
        &self,
        renderer: &PublicationHtmlRenderer,
        route: &str,
        intention: &SiteRoute,
        output: &mut SiteRenderOutput,
    ) -> Result<Vec<u8>> {
        let mut context = base_context(self.assembly, self.site, self.options, route, &self.mount);
        match intention {
            SiteRoute::Repository { source, page } => {
                self.render_repository(renderer, route, source, page, context)
            }
            SiteRoute::Composed { assembly: page, .. } => {
                self.render_composed(renderer, route, page, &context, output)
            }
            SiteRoute::Document { source } => {
                self.render_document(renderer, source, route, context, &mut output.stylesheets)
            }
            SiteRoute::Tag { label, resources } => {
                let page = tag_page(self.assembly, self.registry, label, resources)?;
                context.insert("tag_name", label);
                self.render_composed(renderer, route, &page, &context, output)
            }
            SiteRoute::Redirect { target, source } => {
                self.redirect(renderer, target, source, context)
            }
            SiteRoute::SearchPage => self.search_page(renderer, context, &mut output.stylesheets),
            SiteRoute::SearchIndex { resources } => {
                search_index(self.assembly, resources).map(String::into_bytes)
            }
            SiteRoute::SearchClient => Ok(include_bytes!("../../support/web/search.js").to_vec()),
        }
    }

    fn render_repository(
        &self,
        renderer: &PublicationHtmlRenderer,
        route: &str,
        source: &ResourceRef,
        page: &Page,
        mut context: Context,
    ) -> Result<Vec<u8>> {
        let catalog = self.assembly.catalog();
        let repo = catalog.repository(source.id.leaf())?;
        if page == &Page::Archive {
            return repo
                .archive
                .clone()
                .ok_or_else(|| failure(Code::InvalidSource, "snapshot archive unavailable"));
        }
        let links = self.source_links.get(route).map_or(&[][..], Vec::as_slice);
        let body = browser::render(repo, page, &self.mount, links)?;
        if page == &Page::Style {
            return Ok(body.into_bytes());
        }
        let stylesheet = self
            .mount
            .join(&git::route(repo, &Page::Style))
            .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?;
        context.insert("repository_css", stylesheet.as_str());
        context.insert("title", &repository_title(page, &repo.config.id));
        renderer
            .owned_page(
                "publications/repository.tera",
                Some(body),
                context,
                catalog.limits(),
            )
            .map(String::into_bytes)
    }

    fn render_composed(
        &self,
        renderer: &PublicationHtmlRenderer,
        route: &str,
        page: &PublicationAssembly,
        context: &Context,
        output: &mut SiteRenderOutput,
    ) -> Result<Vec<u8>> {
        let result = renderer.render_mounted(
            page,
            self.registry,
            self.site,
            "publications/site_page.tera",
            Some(context),
            &self.local_urls,
        )?;
        output.stylesheets.extend(result.stylesheets);
        output.pages.insert(route.into(), result.manifest);
        Ok(result.html.into_bytes())
    }

    fn render_document(
        &self,
        renderer: &PublicationHtmlRenderer,
        source: &ResourceRef,
        route: &str,
        mut context: Context,
        stylesheets: &mut BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        stylesheets.insert("article.css".into());
        let catalog = self.assembly.catalog();
        let entry = catalog.resolve_resource(source)?;
        let doc = entry.handle().try_local_document()?;
        let backlinks = self
            .backlinks
            .get(&source.id)
            .map_or(&[][..], Vec::as_slice);
        insert_document_context(&mut context, self.assembly, source, entry, doc, backlinks)?;
        if doc.metadata.comments {
            stylesheets.insert("comments.css".into());
            insert_discussion_context(&mut context, self.options, &source.id)?;
        }
        let addresses = DocumentAddresses::resolve(catalog, entry, route, &self.mount)?;
        context.insert("page_preview", &addresses.preview(doc)?);
        let body = self.render_document_body(doc, &addresses)?;
        renderer
            .owned_page(
                "publications/document.tera",
                Some(body),
                context,
                catalog.limits(),
            )
            .map(String::into_bytes)
    }

    fn render_document_body(
        &self,
        document: &Document,
        addresses: &DocumentAddresses,
    ) -> Result<String> {
        let mut fragments = berlin_document_html::FragmentContext::default();
        crate::visit_resource_urls(
            &document.blocks,
            crate::FragmentLinks::Preserve,
            &mut |source| {
                fragments.destinations.insert(
                    source.to_owned(),
                    addresses.resolve_url(source)?.to_string(),
                );
                Ok(())
            },
        )?;
        self.semantic
            .render_fragment(
                &document.blocks,
                &fragments,
                None,
                self.assembly.catalog().limits().output_bytes,
            )
            .map(|html| html.into_string())
            .map_err(|e| failure(Code::TemplateContextFailure, e.to_string()))
    }

    fn redirect(
        &self,
        renderer: &PublicationHtmlRenderer,
        target: &str,
        source: &ResourceRef,
        mut context: Context,
    ) -> Result<Vec<u8>> {
        context.insert("redirect_target", target);
        context.insert(
            "destination",
            self.mount
                .join(target)
                .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?
                .as_str(),
        );
        context.insert(
            "page_title",
            &self
                .assembly
                .catalog()
                .resolve_resource(source)?
                .descriptor()
                .title,
        );
        renderer
            .owned_page(
                "publications/redirect.tera",
                None,
                context,
                self.assembly.catalog().limits(),
            )
            .map(String::into_bytes)
    }

    fn search_page(
        &self,
        renderer: &PublicationHtmlRenderer,
        mut context: Context,
        stylesheets: &mut BTreeSet<String>,
    ) -> Result<Vec<u8>> {
        stylesheets.insert("search.css".into());
        stylesheets.insert("overview.css".into());
        context.insert(
            "search_index_version",
            self.assembly.composition_fingerprint(),
        );
        renderer
            .owned_page(
                "search.tera",
                None,
                context,
                self.assembly.catalog().limits(),
            )
            .map(String::into_bytes)
    }
}

struct SiteRenderOutput {
    files: BTreeMap<String, Vec<u8>>,
    total_bytes: usize,
    repository_bytes: usize,
    stylesheets: BTreeSet<String>,
    pages: BTreeMap<String, PublicationManifest>,
}

impl SiteRenderOutput {
    fn new() -> Self {
        Self {
            files: BTreeMap::new(),
            total_bytes: 0,
            repository_bytes: 0,
            stylesheets: BTreeSet::from([
                "vendor.css".into(),
                "notebook.css".into(),
                "plain.css".into(),
                "project.css".into(),
            ]),
            pages: BTreeMap::new(),
        }
    }

    // A Git site has many independent source pages. Bound their combined
    // output separately, preserving the existing budget for all other pages.
    fn install_repository(
        &mut self,
        route: &str,
        bytes: Vec<u8>,
        limits: &PublicationLimits,
    ) -> Result<()> {
        let aggregate = limits.output_bytes.saturating_mul(8);
        if bytes.len() > limits.output_bytes
            || bytes.len() > aggregate.saturating_sub(self.repository_bytes)
        {
            return Err(failure(
                Code::ResourceLimit,
                format!("Git output budget exceeded at {route}"),
            ));
        }
        self.repository_bytes += bytes.len();
        self.files.insert(route.into(), bytes);
        Ok(())
    }

    fn install(&mut self, route: &str, bytes: Vec<u8>, limits: &PublicationLimits) -> Result<()> {
        let total = self
            .total_bytes
            .checked_add(bytes.len())
            .ok_or_else(|| failure(Code::ResourceLimit, "site output byte overflow"))?;
        if total > limits.output_bytes {
            return Err(failure(
                Code::ResourceLimit,
                "cumulative rendered site byte limit exceeded",
            ));
        }
        self.total_bytes = total;
        self.files.insert(route.into(), bytes);
        Ok(())
    }

    fn finish(
        self,
        renderer: &PublicationHtmlRenderer,
        input: &SiteRenderInput<'_>,
    ) -> Result<HtmlSite> {
        let SiteRenderInput {
            assembly,
            site,
            options,
            ..
        } = input;
        let catalog = assembly.catalog();
        let render_input_fingerprint = fingerprint(
            "resource-site-render-input/v1",
            &(
                assembly.composition_fingerprint(),
                catalog.input_digest(),
                catalog.original_urls_digest(),
                &renderer.input_digests,
                site,
                options,
                &self.stylesheets,
            ),
        )?;
        let manifest = SiteManifest {
            schema_version: 1,
            site_id: assembly.spec().id.clone(),
            catalog_digest: catalog.input_digest().into(),
            queries: assembly.spec().queries.clone(),
            source_scope: assembly.source_scope_evidence().clone(),
            catalog_inputs: catalog.input_sources().to_vec(),
            output: None,
            composition_fingerprint: assembly.composition_fingerprint().into(),
            render_input_fingerprint,
            repositories: mounted(assembly)
                .map(git::Evidence::from_snapshot)
                .collect::<Result<_>>()?,
            citations: published_citations(assembly).cloned().collect(),
            routes: self.files.keys().cloned().collect(),
            pages: self.pages,
            render_inputs: renderer.input_digests.clone(),
        };
        Ok(HtmlSite {
            files: self.files,
            stylesheets: self.stylesheets,
            manifest,
        })
    }
}

fn validate_options(catalog: &PublicationCatalog, options: &SiteHtmlOptions) -> Result<()> {
    let limits = catalog.limits();
    for value in options
        .github
        .iter()
        .chain(options.linkedin.iter())
        .chain(options.twitter.iter())
    {
        if value.len() > catalog.options().resource_limits.url_bytes {
            return Err(failure(
                Code::ResourceLimit,
                "profile URL byte limit exceeded",
            ));
        }
        let url: url::Url = value
            .parse()
            .map_err(|e| failure(Code::UnsafeUrl, format!("profile URL: {e}")))?;
        validate_public_url(&url)?;
    }
    if options
        .description
        .as_ref()
        .is_some_and(|s| s.len() > limits.string_bytes)
    {
        return Err(failure(
            Code::ResourceLimit,
            "site description byte limit exceeded",
        ));
    }
    Ok(())
}

fn mounted(assembly: &SiteAssembly) -> impl Iterator<Item = &berlin_git::Snapshot> {
    assembly
        .spec()
        .entries
        .iter()
        .filter_map(|entry| match entry {
            SiteEntrySpec::Repository { id } => assembly.catalog().repository(id).ok(),
            _ => None,
        })
}

fn published_citations(assembly: &SiteAssembly) -> impl Iterator<Item = &git::Citation> {
    assembly.catalog().citations().iter().filter(|c| {
        ResourceId::local(&c.document).is_ok_and(|id| assembly.document_routes().contains_key(&id))
    })
}

fn source_links(
    assembly: &SiteAssembly,
    mount: &url::Url,
) -> Result<BTreeMap<String, Vec<browser::Backlink>>> {
    let mut links = BTreeMap::<String, Vec<browser::Backlink>>::new();
    for citation in published_citations(assembly) {
        let id = ResourceId::local(&citation.document)?;
        let mut url = mount
            .join(&assembly.document_routes()[&id])
            .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?;
        url.set_fragment(Some(&citation.anchor));
        let repo = assembly.catalog().repository(&citation.repository)?;
        let file = git::file_route(repo, &citation.commit, &citation.path);
        let commit = git::route(repo, &Page::Commit(citation.commit.clone()));
        let title = &assembly.catalog().get(&id)?.descriptor().title;
        for key in [file, commit] {
            links.entry(key).or_default().push(browser::Backlink {
                path: citation.path.clone(),
                title: title.clone(),
                url: url.to_string(),
                first: citation.first,
                last: citation.last,
            });
        }
    }
    Ok(links)
}

fn repository_title(page: &Page, name: &str) -> String {
    let label = match page {
        Page::File { path, .. } | Page::Doc(path) => path,
        Page::Tree(path) if !path.is_empty() => path,
        Page::Tree(_) => "Files",
        Page::History => "History",
        Page::Releases => "Releases",
        Page::Commit(id) => id,
        _ => return name.to_owned(),
    };
    format!("{label} | {name}")
}

fn site_urls(assembly: &SiteAssembly, mount: &url::Url) -> Result<BTreeMap<ResourceId, String>> {
    let mut local_urls = BTreeMap::new();
    for (id, route) in assembly.document_routes() {
        local_urls.insert(
            id.clone(),
            mount
                .join(route)
                .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?
                .to_string(),
        );
    }
    for repo in mounted(assembly) {
        let url = mount
            .join(&git::route(repo, &Page::Home))
            .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?;
        local_urls.insert(ResourceId::git(&repo.config.id)?, url.to_string());
    }
    Ok(local_urls)
}

fn collect_backlinks(
    assembly: &SiteAssembly,
    mount: &url::Url,
) -> Result<BTreeMap<ResourceId, Vec<Backlink>>> {
    let catalog = assembly.catalog();
    let mut backlinks = BTreeMap::<ResourceId, Vec<Backlink>>::new();
    for (id, route) in assembly.document_routes() {
        let doc = catalog.get(id)?.handle().try_local_document()?;
        let mut seen = BTreeSet::new();
        for reference in doc.references() {
            let target = ResourceId::local(&reference.link.target.0)?;
            if target == *id || !seen.insert((target.clone(), reference.passage)) {
                continue;
            }
            let mut url = mount
                .join(route)
                .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?;
            url.set_fragment(Some(&reference.link.anchor.0));
            let path = url
                .path()
                .strip_prefix(mount.path().trim_end_matches('/'))
                .unwrap_or(url.path());
            backlinks.entry(target).or_default().push(Backlink {
                source_id: id.leaf().into(),
                title: doc.metadata.title.clone().unwrap_or_default(),
                path: format!("{path}#{}", url.fragment().unwrap_or_default()),
                excerpt: reference.excerpt.chars().take(280).collect(),
            });
        }
    }
    Ok(backlinks)
}

fn tag_page(
    assembly: &SiteAssembly,
    registry: &ComponentRegistry,
    label: &str,
    resources: &[ResourceRef],
) -> Result<PublicationAssembly> {
    let children = resources
        .iter()
        .map(|r| ResourceCard::builder().resource(r.clone()).build())
        .collect::<Vec<_>>();
    let page = PublicationSpec::new(
        PublicationMetadata {
            id: PublicationId(format!("{}:tag:{label}", assembly.spec().id.0)),
            title: label.into(),
            description: None,
        },
        Portfolio::builder().body(ViewFragment(children)).build(),
    )?;
    PublicationAssembly::resolve(&page, assembly.catalog().clone(), registry)
}

fn insert_document_context(
    context: &mut Context,
    assembly: &SiteAssembly,
    source: &ResourceRef,
    entry: &ResourceEntry,
    doc: &Document,
    backlinks: &[Backlink],
) -> Result<()> {
    context.insert("page_id", source.id.leaf());
    context.insert("page_title", &entry.descriptor().title);
    context.insert("title", &entry.descriptor().title);
    context.insert("page_description", &entry.descriptor().description);
    context.insert("page_kind", &doc.kind);
    let kind = entry.descriptor().kind.as_str();
    context.insert("page_format_label", &format_label(kind));
    context.insert(
        "page_reading_minutes",
        &crate::reading::reading_minutes(doc, kind)?,
    );
    context.insert("page_author", &doc.metadata.authors);
    context.insert("page_published", &doc.metadata.published);
    context.insert("page_modified", &doc.metadata.modified);
    let tags = entry
        .descriptor()
        .topics
        .iter()
        .map(|tag| {
            let route = tag_route(tag)?;
            let target = assembly
                .routes()
                .contains_key(&route)
                .then(|| format!("/{route}"));
            Ok(json!({"name":tag,"target":target}))
        })
        .collect::<Result<Vec<_>>>()?;
    context.insert("page_tags", &tags);
    context.insert("page_comments", &doc.metadata.comments);
    context.insert("page_backlinks", backlinks);
    Ok(())
}

fn insert_discussion_context(
    context: &mut Context,
    options: &SiteHtmlOptions,
    id: &ResourceId,
) -> Result<()> {
    let settings = options.discussion.as_ref().ok_or_else(|| {
        failure(
            Code::InvalidProperty,
            "comments require discussion settings",
        )
    })?;
    validate_discussion(settings)?;
    let term = format!("berlin:{}", id.leaf());
    let mut url = url::Url::parse(&format!("https://github.com/{}/discussions", settings.repo))
        .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("discussions_q", &format!("\"{term}\""));
    context.insert("page_discussion_term", &term);
    context.insert("page_discussion_url", url.as_str());
    Ok(())
}

struct DocumentAddresses {
    original: url::Url,
    source_mount: url::Url,
}

impl DocumentAddresses {
    fn resolve(
        catalog: &PublicationCatalog,
        entry: &ResourceEntry,
        route: &str,
        mount: &url::Url,
    ) -> Result<Self> {
        let original = entry
            .original_url()
            .map(str::parse)
            .transpose()
            .map_err(|e| failure(Code::UnsafeUrl, format!("source URL: {e}")))?
            .unwrap_or(
                mount
                    .join(route)
                    .map_err(|e| failure(Code::UnsafeUrl, e.to_string()))?,
            );
        let source_mount = catalog
            .options()
            .source_site_url
            .as_ref()
            .map(mount_url)
            .transpose()?
            .unwrap_or_else(|| mount.clone());
        Ok(Self {
            original,
            source_mount,
        })
    }

    fn resolve_url(&self, value: &str) -> Result<url::Url> {
        resolve_source_url(value, &self.original, Some(&self.source_mount))
    }

    fn preview(&self, doc: &Document) -> Result<Option<PreviewView>> {
        doc.metadata
            .preview
            .as_ref()
            .map(|preview| {
                Ok(PreviewView::local(
                    self.resolve_url(&preview.source)?,
                    preview,
                ))
            })
            .transpose()
    }
}

fn tag_route(tag: &str) -> Result<String> {
    use slugify::slugify;
    let slug = slugify!(tag);
    if slug.is_empty() {
        return Err(failure(Code::UnsafeUrl, "tag has no route"));
    }
    Ok(format!("tags/{slug}.html"))
}
fn base_context(
    assembly: &SiteAssembly,
    site: &PublicationSite,
    options: &SiteHtmlOptions,
    route: &str,
    mount: &url::Url,
) -> Context {
    let mut c = Context::new();
    c.insert("config_site_url", mount.as_str().trim_end_matches('/'));
    c.insert(
        "title",
        &site.title.as_ref().unwrap_or(&assembly.spec().title),
    );
    c.insert("author", &site.author.as_deref().unwrap_or_default());
    c.insert(
        "description",
        &options.description.as_deref().unwrap_or_default(),
    );
    c.insert("github", &options.github);
    c.insert("linkedin", &options.linkedin);
    c.insert("twitter", &options.twitter);
    c.insert("config_giscus", &options.discussion);
    c.insert("has_search", &assembly.routes().contains_key("search.html"));
    c.insert(
        "rss_url",
        &options
            .rss
            .then(|| mount.join(RSS_PATH).expect("fixed RSS path").to_string()),
    );
    c.insert(
        "page_path",
        &if route == "index.html" {
            "/".into()
        } else {
            format!("/{route}")
        },
    );
    c.insert("og_image_path", "");
    let mut navigation = assembly
        .spec()
        .entries
        .iter()
        .filter_map(|entry| match entry {
            SiteEntrySpec::Composed { route, view, .. } if route != "index.html" => {
                Some(json!({"path":format!("/{route}"),"title":view.metadata.title}))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for repo in mounted(assembly) {
        let target = git::route(repo, &Page::Home);
        if target != "index.html" {
            navigation.push(json!({"path":format!("/{target}"),"title":repo.config.id}));
        } else {
            c.insert("repository_home", &repo.config.id);
            for (id, path) in assembly.document_routes().iter().take(4) {
                if let Ok(entry) = assembly.catalog().get(id) {
                    navigation
                        .push(json!({"path":format!("/{path}"),"title":entry.descriptor().title}));
                }
            }
        }
    }
    if assembly.routes().contains_key("search.html") {
        navigation.push(json!({"path":"/search.html","title":"Search"}));
    }
    c.insert("site_navigation", &navigation);
    c.insert(
        "notebook_index_path",
        if assembly.routes().contains_key("notes.html") {
            "/notes.html"
        } else {
            "/"
        },
    );
    c
}
fn validate_discussion(settings: &DiscussionSettings) -> Result<()> {
    if settings.repo.split('/').count() != 2
        || settings.repo.split('/').any(|p| {
            p.is_empty()
                || p == "."
                || p == ".."
                || !p
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    {
        return Err(failure(
            Code::InvalidProperty,
            "invalid discussion repository",
        ));
    }
    settings
        .theme
        .as_deref()
        .map_or(Ok(()), validate_discussion_theme)
}

fn validate_discussion_theme(theme: &str) -> Result<()> {
    let url: url::Url = theme
        .parse()
        .map_err(|e| failure(Code::UnsafeUrl, format!("discussion theme: {e}")))?;
    validate_public_url(&url)?;
    if url.scheme() != "https" {
        return Err(failure(Code::UnsafeUrl, "discussion theme must use HTTPS"));
    }
    Ok(())
}
fn search_index(assembly: &SiteAssembly, resources: &[ResourceRef]) -> Result<String> {
    let mut documents = vec![];
    for reference in resources {
        if reference.id.origin() != ResourceOrigin::Git {
            documents.push(search_document(assembly, reference)?);
            continue;
        }
        if let Some(repo) = mounted(assembly).find(|repo| repo.config.id == reference.id.leaf()) {
            add_repository_search(&mut documents, repo, assembly.catalog().limits())?;
        }
    }
    let tag_paths = search_tag_paths(assembly, resources)?;
    serde_json::to_string(&json!({"schema_version":1,"documents":documents,"tag_paths":tag_paths}))
        .map_err(|e| failure(Code::InvalidProperty, e.to_string()))
}

fn add_repository_search(
    documents: &mut Vec<Value>,
    repo: &berlin_git::Snapshot,
    limits: &PublicationLimits,
) -> Result<()> {
    let mut append = |title: &str, route: String, text: &str| {
        documents.push(
            json!({"title":title,"kind":"repository","tags":[],"path":route,
            "sections":[{"heading":"","fragment":null,"text":text}]}),
        );
    };
    append(&repo.config.id, git::route(repo, &Page::Home), &repo.commit);
    for (path, file) in &repo.files {
        let (target, text) = index_target(repo, path, file);
        append(path, target, &text);
    }
    encoded_size(documents, limits.output_bytes)?;
    Ok(())
}

fn index_target(
    repo: &berlin_git::Snapshot,
    path: &str,
    file: &berlin_git::File,
) -> (String, String) {
    if git::is_doc(path, file)
        && let berlin_git::Content::Text(text) = &file.content
    {
        let excerpt = documentation_excerpt(text);
        return (git::route(repo, &Page::Doc(path.into())), excerpt);
    }
    (
        git::file_route(repo, &repo.commit, path),
        repo.config.id.clone(),
    )
}

// Only visible prose belongs in search. Avoid indexing destinations, raw
// HTML, metadata and fenced source examples as ordinary documentation.
fn documentation_excerpt(markdown: &str) -> String {
    use comrak::{Arena, Options, nodes::NodeValue, parse_document};
    const LIMIT: usize = 4096;
    let arena = Arena::new();
    let root = parse_document(&arena, markdown, &Options::default());
    let mut result = String::new();
    for node in root.descendants() {
        if let NodeValue::Text(text) = &node.data().value {
            let end = text.floor_char_boundary(LIMIT - result.len());
            result.push_str(&text[..end]);
            if result.len() >= LIMIT - 3 {
                break;
            }
            result.push(' ');
        }
    }
    result
}

fn search_document(assembly: &SiteAssembly, reference: &ResourceRef) -> Result<Value> {
    let entry = assembly.catalog().resolve_resource(reference)?;
    let descriptor = entry.descriptor();
    let path = assembly
        .document_routes()
        .get(&reference.id)
        .map(String::as_str)
        .or_else(|| entry.original_url())
        .ok_or_else(|| failure(Code::UnsafeUrl, "search resource needs a URL"))?;
    let sections = search_sections(entry)?;
    Ok(
        json!({"title":descriptor.title,"kind":descriptor.kind,"tags":descriptor.topics,"path":path,"sections":sections}),
    )
}

fn search_sections(entry: &ResourceEntry) -> Result<Vec<Value>> {
    let summary = entry
        .descriptor()
        .description
        .as_deref()
        .unwrap_or_default();
    let mut sections = vec![json!({"heading":"","fragment":null,"text":summary})];
    if let ResourceHandle::Local(local) = entry.handle() {
        walk_blocks(&local.document().blocks, &mut |block| {
            add_search_block(&mut sections, block);
            Ok(())
        })?;
    }
    Ok(sections)
}

fn add_search_block(sections: &mut Vec<Value>, block: &Block) {
    if let Block::Section { id, title, .. } = block {
        sections.push(json!({"heading":plain_text(title),"fragment":id.0,"text":""}));
    }
    if let Some(text) = block_text(block) {
        let section = sections.last_mut().expect("initial section");
        section["text"] =
            json!(section["text"].as_str().unwrap_or_default().to_owned() + " " + &text);
    }
}

fn block_text(block: &Block) -> Option<String> {
    match block {
        Block::Paragraph { content } | Block::Heading { content, .. } => Some(plain_text(content)),
        Block::Code(code) => Some(format!(
            "{} {}",
            code.caption
                .as_ref()
                .map(|content| plain_text(content))
                .unwrap_or_default(),
            code.value
        )),
        Block::Math { tex } => Some(tex.clone()),
        Block::Equation(equation) => Some(format!("{} {}", equation.tex, equation.number)),
        Block::Figure(figure) => figure.caption.clone(),
        Block::Table(table) => Some(
            table
                .rows
                .iter()
                .flat_map(|row| row.cells.iter())
                .map(|cell| plain_text(cell))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    }
}

fn search_tag_paths(
    assembly: &SiteAssembly,
    resources: &[ResourceRef],
) -> Result<BTreeMap<String, String>> {
    let catalog = assembly.catalog();
    let mut tag_paths = BTreeMap::new();
    let mut tag_keys = BTreeMap::new();
    for (route, intention) in assembly.routes() {
        if let SiteRoute::Tag { label, .. } = intention {
            tag_paths.insert(label.clone(), route.clone());
            tag_keys.insert(topic_key(label)?, route);
        }
    }
    for reference in resources {
        for tag in &catalog.resolve_resource(reference)?.descriptor().topics {
            let key = topic_key(tag)?;
            if let Some(route) = tag_keys.get(&key) {
                tag_paths.insert(tag.clone(), (*route).clone());
            }
        }
    }
    Ok(tag_paths)
}

#[cfg(test)]
mod git_limits {
    use super::*;
    #[test]
    fn markdown_search_uses_prose_only_and_bounds_utf8() {
        let excerpt = documentation_excerpt(
            "[Guide](hidden)\n\n<script>raw</script>\n\n```rust\nfn example() {}\n```",
        );
        assert_eq!(excerpt.trim(), "Guide");
        let text = documentation_excerpt(&"ä".repeat(3000));
        assert_eq!(text.len(), 4096);
    }
    #[test]
    fn repository_output_has_a_separate_bounded_pool_and_keeps_each_file_limit() {
        let limits = PublicationLimits {
            output_bytes: 4,
            ..Default::default()
        };
        let mut output = SiteRenderOutput::new();
        output
            .install("article.html", vec![42; 4], &limits)
            .unwrap();
        assert!(output.install("extra.html", vec![42], &limits).is_err());
        assert!(
            output
                .install_repository("large", vec![0; 5], &limits)
                .is_err()
        );
        for i in 0..8 {
            output
                .install_repository(&format!("page-{i}"), vec![0; 4], &limits)
                .unwrap();
        }
        let error = output
            .install_repository("overflow", vec![0], &limits)
            .unwrap_err();
        assert_eq!(error.code, Code::ResourceLimit);
        assert_eq!(output.files.len(), 9);
    }
}
