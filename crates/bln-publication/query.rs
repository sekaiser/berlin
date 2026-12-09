//! One deterministic query evaluator shared by Rust and Rhai.
use crate::{
    Code, ContentRef, Diagnostic, PublicationCatalog, ResourceCapability, ResourceEntry,
    ResourceId, ResourceKind, ResourceOrigin, ResourceRef, Result, Stage, fingerprint, topic_key,
};
use berlin_document::PublicationDate;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceOrder {
    Curated,
    #[default]
    PublishedDesc,
    AddedDesc,
    TitleAsc,
    IdAsc,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceQuery {
    pub ids: Option<Vec<ResourceId>>,
    pub origins_any: Option<Vec<ResourceOrigin>>,
    pub kinds_any: Option<Vec<ResourceKind>>,
    pub topics_all: Vec<String>,
    pub topics_any: Option<Vec<String>>,
    pub topics_none: Vec<String>,
    pub author_text: Option<String>,
    pub source_namespace: Option<String>,
    pub capabilities_all: Vec<ResourceCapability>,
    pub published_from: Option<PublicationDate>,
    pub published_to: Option<PublicationDate>,
    pub added_from: Option<PublicationDate>,
    pub added_to: Option<PublicationDate>,
    pub order: ResourceOrder,
    pub limit: Option<usize>,
}
fn invalid(detail: &str) -> Diagnostic {
    Diagnostic::new(Code::InvalidQuery, Stage::Resolution, detail)
}
fn budget(detail: &str) -> Diagnostic {
    Diagnostic::new(Code::ResourceLimit, Stage::Resolution, detail)
}
fn unique<T: Ord + Clone>(values: &[T]) -> Result<()> {
    let mut seen = BTreeSet::new();
    if values.iter().any(|v| !seen.insert(v.clone())) {
        return Err(invalid("duplicate query term"));
    }
    Ok(())
}
fn normalized_topics(values: &[String]) -> Result<Vec<String>> {
    let mut keys = values
        .iter()
        .map(|value| topic_key(value))
        .collect::<Result<Vec<_>>>()?;
    unique(&keys)?;
    keys.sort();
    Ok(keys)
}

impl ResourceQuery {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn normalized(&self, catalog: &PublicationCatalog) -> Result<Self> {
        crate::canonical::encoded_size(self, catalog.limits().property_bytes)?;
        self.validate_source_limits(catalog)?;
        self.validate_term_count(catalog.options().resource_limits.query_terms)?;
        self.validate_filters()?;
        self.validate_unique_terms(catalog.options().resource_limits.id_bytes)?;
        let mut query = self.clone();
        query.normalize_terms()?;
        query.normalize_author()?;
        query.validate_namespace(catalog)?;
        query.validate_encoded_limits(catalog.limits())?;
        Ok(query)
    }

    fn validate_source_limits(&self, catalog: &PublicationCatalog) -> Result<()> {
        if self.limit == Some(0)
            || self
                .limit
                .is_some_and(|n| n > catalog.limits().query_sources)
        {
            return Err(budget(
                "selection limit must be positive and within query_sources",
            ));
        }
        if self
            .ids
            .as_ref()
            .is_some_and(|ids| ids.len() > catalog.limits().query_sources)
        {
            return Err(budget("curated identity count exceeds query_sources"));
        }
        Ok(())
    }

    fn validate_term_count(&self, limit: usize) -> Result<()> {
        let count = [
            self.origins_any.as_ref().map_or(0, Vec::len),
            self.kinds_any.as_ref().map_or(0, Vec::len),
            self.topics_all.len(),
            self.topics_any.as_ref().map_or(0, Vec::len),
            self.topics_none.len(),
            self.capabilities_all.len(),
        ]
        .into_iter()
        .try_fold(0usize, |sum, n| {
            sum.checked_add(n)
                .ok_or_else(|| budget("query term count overflow"))
        })?;
        if count > limit {
            return Err(budget("query term count exceeded"));
        }
        Ok(())
    }

    fn validate_filters(&self) -> Result<()> {
        if self.topics_any.as_ref().is_some_and(Vec::is_empty)
            || self.origins_any.as_ref().is_some_and(Vec::is_empty)
            || self.kinds_any.as_ref().is_some_and(Vec::is_empty)
        {
            return Err(invalid("an explicit any filter must not be empty"));
        }
        if self.order == ResourceOrder::Curated && self.ids.is_none() {
            return Err(invalid("curated order requires explicit IDs"));
        }
        for (from, to) in [
            (&self.published_from, &self.published_to),
            (&self.added_from, &self.added_to),
        ] {
            if from.as_ref().zip(to.as_ref()).is_some_and(|(a, b)| a > b) {
                return Err(invalid("query date range is reversed"));
            }
        }
        Ok(())
    }

    fn validate_unique_terms(&self, id_bytes: usize) -> Result<()> {
        if let Some(ids) = &self.ids {
            if ids.iter().any(|id| id.leaf().len() > id_bytes) {
                return Err(budget("query resource identity byte limit exceeded"));
            }
            unique(ids)?;
        }
        if let Some(kinds) = &self.kinds_any {
            unique(kinds)?;
        }
        if let Some(origins) = &self.origins_any {
            unique(origins)?;
        }
        unique(&self.capabilities_all)?;
        Ok(())
    }

    fn normalize_terms(&mut self) -> Result<()> {
        self.topics_all = normalized_topics(&self.topics_all)?;
        self.topics_none = normalized_topics(&self.topics_none)?;
        self.topics_any = self
            .topics_any
            .as_deref()
            .map(normalized_topics)
            .transpose()?;
        if let Some(kinds) = &mut self.kinds_any {
            kinds.sort();
        }
        if let Some(origins) = &mut self.origins_any {
            origins.sort();
        }
        self.capabilities_all.sort();
        Ok(())
    }

    fn normalize_author(&mut self) -> Result<()> {
        if let Some(author) = &mut self.author_text {
            if author.trim().is_empty()
                || author.len() > 256
                || author.chars().any(char::is_control)
            {
                return Err(invalid(
                    "author_text must be a bounded nonempty search string",
                ));
            }
            *author = author.trim().to_lowercase();
            if author.len() > 256 {
                return Err(invalid("normalized author search string is too long"));
            }
        }
        Ok(())
    }

    fn validate_namespace(&self, catalog: &PublicationCatalog) -> Result<()> {
        if let Some(namespace) = &self.source_namespace {
            if !crate::resources::valid_source_namespace(namespace) {
                return Err(invalid("source_namespace must be a declared source name"));
            }
            if !catalog
                .input_sources()
                .iter()
                .any(|source| source.namespace == *namespace)
            {
                return Err(invalid("unknown source namespace"));
            }
        }
        Ok(())
    }

    fn validate_encoded_limits(&self, limits: &crate::PublicationLimits) -> Result<()> {
        let encoded = crate::canonical_bytes(self)?;
        if encoded.len() > limits.property_bytes {
            return Err(budget("query property byte limit exceeded"));
        }
        for text in self
            .topics_all
            .iter()
            .chain(self.topics_any.iter().flatten())
            .chain(self.topics_none.iter())
            .chain(self.author_text.iter())
            .chain(self.source_namespace.iter())
        {
            if text.len() > limits.string_bytes {
                return Err(budget("query string byte limit exceeded"));
            }
        }
        Ok(())
    }
}

/// Read-only ordered selection. Source records are shared with the catalog.
#[derive(Clone, Debug)]
pub struct ResourceSelection {
    catalog: PublicationCatalog,
    ids: Arc<[ResourceId]>,
    query: ResourceQuery,
    query_digest: String,
    selection_digest: String,
    examined: usize,
}
impl ResourceSelection {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    pub fn ids(&self) -> &[ResourceId] {
        &self.ids
    }
    pub fn query(&self) -> &ResourceQuery {
        &self.query
    }
    pub fn query_digest(&self) -> &str {
        &self.query_digest
    }
    pub fn selection_digest(&self) -> &str {
        &self.selection_digest
    }
    pub fn examined_candidates(&self) -> usize {
        self.examined
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &ResourceEntry> {
        self.ids.iter().map(|id| {
            self.catalog
                .get(id)
                .expect("selection IDs belong to an immutable catalog")
        })
    }
    pub fn get(&self, id: &ResourceId) -> Option<&ResourceEntry> {
        self.ids
            .contains(id)
            .then(|| self.catalog.get(id).expect("immutable selection"))
    }
    pub fn local_documents(&self) -> Result<Vec<ContentRef>> {
        self.iter()
            .map(|entry| {
                entry.handle().try_local_document()?;
                Ok(ContentRef {
                    id: berlin_document::ContentId(entry.descriptor().id.leaf().into()),
                    expected_source_hash: Some(entry.source().sha256.clone()),
                    expected_document_digest: Some(entry.descriptor().revision.clone()),
                })
            })
            .collect()
    }
}
impl IntoIterator for ResourceSelection {
    type Item = ResourceRef;
    type IntoIter = std::vec::IntoIter<ResourceRef>;
    fn into_iter(self) -> Self::IntoIter {
        self.ids
            .iter()
            .cloned()
            .map(ResourceRef::new)
            .collect::<Vec<_>>()
            .into_iter()
    }
}

enum Seed<'a> {
    All,
    Ids(&'a [ResourceId]),
    Sets(Vec<&'a BTreeSet<ResourceId>>),
}
fn consider<'a>(seed: &mut Seed<'a>, size: &mut usize, sets: Vec<&'a BTreeSet<ResourceId>>) {
    let estimate = sets.iter().map(|set| set.len()).sum::<usize>();
    if estimate < *size {
        *size = estimate;
        *seed = Seed::Sets(sets);
    }
}

impl ResourceQuery {
    fn matches_entry(&self, entry: &ResourceEntry, catalog: &PublicationCatalog) -> bool {
        self.matches_kind_and_origin(entry)
            && self.matches_topics(entry, catalog)
            && self.matches_metadata(entry)
            && self.matches_dates(entry)
    }

    fn matches_kind_and_origin(&self, entry: &ResourceEntry) -> bool {
        let descriptor = entry.descriptor();
        self.origins_any
            .as_ref()
            .is_none_or(|origins| origins.contains(&descriptor.origin))
            && self
                .kinds_any
                .as_ref()
                .is_none_or(|kinds| kinds.contains(&descriptor.kind))
    }

    fn matches_topics(&self, entry: &ResourceEntry, catalog: &PublicationCatalog) -> bool {
        let topic = |key: &String| {
            catalog
                .topic_index(key)
                .is_some_and(|set| set.contains(&entry.descriptor().id))
        };
        self.topics_all.iter().all(topic)
            && self
                .topics_any
                .as_ref()
                .is_none_or(|tags| tags.iter().any(topic))
            && !self.topics_none.iter().any(topic)
    }

    fn matches_metadata(&self, entry: &ResourceEntry) -> bool {
        let descriptor = entry.descriptor();
        self.capabilities_all
            .iter()
            .all(|cap| descriptor.capabilities.contains(cap))
            && self
                .source_namespace
                .as_ref()
                .is_none_or(|name| name == &entry.source().namespace)
            && self.author_text.as_ref().is_none_or(|text| {
                descriptor
                    .authors
                    .iter()
                    .any(|author| author.to_lowercase().contains(text))
            })
    }

    fn matches_dates(&self, entry: &ResourceEntry) -> bool {
        let descriptor = entry.descriptor();
        date_in_range(
            descriptor.published.as_ref(),
            self.published_from.as_ref(),
            self.published_to.as_ref(),
        ) && date_in_range(
            descriptor.added.as_ref(),
            self.added_from.as_ref(),
            self.added_to.as_ref(),
        )
    }
}

fn date_in_range(
    date: Option<&PublicationDate>,
    from: Option<&PublicationDate>,
    to: Option<&PublicationDate>,
) -> bool {
    (from.is_none() && to.is_none())
        || date.is_some_and(|date| {
            from.is_none_or(|from| date >= from) && to.is_none_or(|to| date <= to)
        })
}

impl ResourceOrder {
    fn arrange(self, entries: &mut [&ResourceEntry]) {
        if self != Self::Curated {
            entries.sort_by(|left, right| self.compare(left, right));
        }
    }

    fn compare(self, left: &ResourceEntry, right: &ResourceEntry) -> std::cmp::Ordering {
        let left = left.descriptor();
        let right = right.descriptor();
        let order = match self {
            Self::PublishedDesc => compare_dates(&left.published, &right.published),
            Self::AddedDesc => compare_dates(&left.added, &right.added),
            Self::TitleAsc => left.title.cmp(&right.title),
            Self::Curated | Self::IdAsc => std::cmp::Ordering::Equal,
        };
        order.then_with(|| left.id.cmp(&right.id))
    }
}

fn compare_dates(
    left: &Option<PublicationDate>,
    right: &Option<PublicationDate>,
) -> std::cmp::Ordering {
    match (left, right) {
        (Some(left), Some(right)) => right.cmp(left),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

impl PublicationCatalog {
    pub fn select(&self, query: &ResourceQuery) -> Result<ResourceSelection> {
        let query = query.normalized(self)?;
        let candidates = self.candidate_ids(&query)?;
        let examined = candidates.len();
        let mut entries = self.matching_entries(candidates, &query)?;
        query.order.arrange(&mut entries);
        if let Some(limit) = query.limit {
            entries.truncate(limit);
        }
        let query_digest = fingerprint("resource-query/v1", &query)?;
        let selection_digest = fingerprint(
            "resource-selection/v1",
            &(
                &query_digest,
                entries
                    .iter()
                    .map(|e| (&e.descriptor().id, &e.descriptor().revision))
                    .collect::<Vec<_>>(),
            ),
        )?;
        let ids = entries
            .iter()
            .map(|e| e.descriptor().id.clone())
            .collect::<Vec<_>>()
            .into();
        Ok(ResourceSelection {
            catalog: self.clone(),
            ids,
            query,
            query_digest,
            selection_digest,
            examined,
        })
    }

    fn candidate_ids<'a>(&'a self, query: &'a ResourceQuery) -> Result<Vec<&'a ResourceId>> {
        let seed = if let Some(ids) = &query.ids {
            for id in ids {
                self.get(id)?;
            }
            Seed::Ids(ids)
        } else {
            self.indexed_seed(query)
        };
        Ok(match seed {
            Seed::All => self
                .resources()
                .map(|entry| &entry.descriptor().id)
                .collect(),
            Seed::Ids(ids) => ids.iter().collect(),
            Seed::Sets(sets) => sets
                .into_iter()
                .flatten()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        })
    }

    fn indexed_seed(&self, query: &ResourceQuery) -> Seed<'_> {
        // Estimate cardinality using index lengths, not scans. Materialize only
        // the smallest indexed seed; remaining predicates check existing sets.
        let mut size = self.len();
        let mut seed = Seed::All;
        if let Some(kinds) = &query.kinds_any {
            consider(
                &mut seed,
                &mut size,
                kinds
                    .iter()
                    .filter_map(|kind| self.kind_index(kind))
                    .collect(),
            );
        }
        if let Some(origins) = &query.origins_any {
            consider(
                &mut seed,
                &mut size,
                origins
                    .iter()
                    .filter_map(|origin| self.origin_index(*origin))
                    .collect(),
            );
        }
        for tag in &query.topics_all {
            consider(
                &mut seed,
                &mut size,
                self.topic_index(tag).into_iter().collect(),
            );
        }
        if let Some(tags) = &query.topics_any {
            consider(
                &mut seed,
                &mut size,
                tags.iter()
                    .filter_map(|tag| self.topic_index(tag))
                    .collect(),
            );
        }
        seed
    }

    fn matching_entries<'a>(
        &'a self,
        candidates: Vec<&ResourceId>,
        query: &ResourceQuery,
    ) -> Result<Vec<&'a ResourceEntry>> {
        let mut entries = Vec::new();
        for id in candidates {
            let entry = self.get(id)?;
            if query.matches_entry(entry, self) {
                entries.push(entry);
                if query.limit.is_none() && entries.len() > self.limits().query_sources {
                    return Err(budget(
                        "query selection exceeds query_sources; supply an explicit limit",
                    ));
                }
            }
        }
        Ok(entries)
    }
}
