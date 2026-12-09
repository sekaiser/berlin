//! Site-relative URL resolution and versions of final, recursively prepared assets.
use anyhow::{Context, Error, bail};
use percent_encoding::percent_decode_str;
use url::Url;

use super::ProductionSite;

pub(super) struct LocalReference {
    pub path: String,
    pub url: Url,
}

impl ProductionSite<'_> {
    pub(super) fn page_url(&self, name: &str) -> Result<Url, Error> {
        let mut url = self.base.clone();
        if name != "index.html" {
            url.path_segments_mut()
                .map_err(|_| anyhow::anyhow!("invalid site base"))?
                .pop_if_empty()
                .extend(name.split('/'));
        }
        Ok(url)
    }

    pub(super) fn local_reference(
        &self,
        value: &str,
        owner: &str,
    ) -> Result<Option<LocalReference>, Error> {
        let value = value.trim();
        let Some(mut url) = self.resolve_web_url(value, owner)? else {
            return Ok(None);
        };
        if url.path() == self.base.path().trim_end_matches('/') {
            url.set_path(self.base.path());
        }
        let declared_original = self.is_declared_original(&url);
        if declared_original && !url.path().starts_with(self.base.path()) {
            return Ok(None);
        }
        let path = self.site_path(&url, owner, value)?;
        if self.known.contains(&path) {
            return Ok(Some(LocalReference { path, url }));
        }
        if declared_original {
            return Ok(None);
        }
        bail!("Missing local destination in {owner}: {value} ({path})");
    }

    fn resolve_web_url(&self, value: &str, owner: &str) -> Result<Option<Url>, Error> {
        let page = self.page_url(owner)?;
        let url = if self.authored_site_path(value) {
            self.base.join(value.trim_start_matches('/'))?
        } else {
            page.join(value)?
        };
        let inside = web_reference(&url, owner, value)? && url.origin() == self.base.origin();
        Ok(inside.then_some(url))
    }

    fn authored_site_path(&self, value: &str) -> bool {
        // Already-prefixed paths must not gain the repository prefix twice.
        let base = self.base.path();
        value.starts_with('/')
            && !value.starts_with("//")
            && !value.starts_with(base)
            && value.split(['?', '#']).next() != Some(base.trim_end_matches('/'))
    }

    fn is_declared_original(&self, url: &Url) -> bool {
        let mut without_fragment = url.clone();
        without_fragment.set_fragment(None);
        self.outbound.contains(without_fragment.as_str())
    }

    fn site_path(&self, url: &Url, owner: &str, value: &str) -> Result<String, Error> {
        let path = url
            .path()
            .strip_prefix(self.base.path())
            .with_context(|| format!("URL escapes site base in {owner}: {value}"))?;
        let mut path = percent_decode_str(path).decode_utf8()?.into_owned();
        if path.is_empty() || path.ends_with('/') {
            path.push_str("index.html");
        }
        Ok(path)
    }

    pub(super) fn reference(&mut self, value: &str, owner: &str) -> Result<String, Error> {
        let Some(mut reference) = self.local_reference(value, owner)? else {
            return Ok(value.to_owned());
        };
        self.validate_fragment(&reference, owner)?;
        if value.trim().starts_with('#') {
            return Ok(value.to_owned());
        }
        // A subscription endpoint must stay stable as new items arrive.
        if !self.pages.contains_key(&reference.path)
            && reference.path != berlin_publication_html::RSS_PATH
        {
            let hash = self.asset_hash(&reference.path)?;
            let query = reference
                .url
                .query_pairs()
                .filter(|(name, _)| name != "v")
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect::<Vec<_>>();
            reference.url.set_query(None);
            reference
                .url
                .query_pairs_mut()
                .extend_pairs(query)
                .append_pair("v", &hash);
        }
        Ok(reference.url.into())
    }

    fn validate_fragment(&self, reference: &LocalReference, owner: &str) -> Result<(), Error> {
        if let Some(fragment) = reference
            .url
            .fragment()
            .filter(|fragment| !fragment.is_empty())
        {
            let page = self.pages.get(&reference.path).map(|page| {
                page.redirect
                    .as_ref()
                    .and_then(|target| self.pages.get(target))
                    .unwrap_or(page)
            });
            let fragment = percent_decode_str(fragment).decode_utf8()?;
            if let Some(page) = page
                && !page.ids.contains(fragment.as_ref())
            {
                bail!("Missing fragment in {owner}: {}#{fragment}", reference.path);
            }
        }
        Ok(())
    }
}

fn web_reference(url: &Url, owner: &str, value: &str) -> Result<bool, Error> {
    match url.scheme() {
        "data" | "mailto" | "tel" => return Ok(false),
        "http" | "https" => {}
        _ => bail!("Unsafe URL in {owner}: {value}"),
    }
    if url.host_str().is_some_and(is_preview_host) || url.path().contains("/__berlin/") {
        bail!("Preview URL in {owner}: {value}");
    }
    Ok(true)
}

fn is_preview_host(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host.starts_with("0.")
        || host == "[::1]"
        || host == "[::]"
}
