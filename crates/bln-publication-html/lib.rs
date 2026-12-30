//! HTML adapter boundary. Receives effective immutable presentation inputs from
//! orchestration; it must not discover source roots or perform deployment.

mod audit;
mod git;
mod reading;
mod renderer;
pub use renderer::*;

use berlin_document_html::FragmentContext;
use berlin_publication::{OccurrenceId, ResolvedExcerpt, Result, visit_block_inlines, walk_blocks};
use std::collections::HashMap;

/// Projection from a validated excerpt, not a rewrite of generated HTML.
pub fn excerpt_context(
    excerpt: &ResolvedExcerpt,
    occurrence: &OccurrenceId,
    heading_offset: i8,
) -> Result<FragmentContext> {
    let mut destinations = HashMap::new();
    for anchor in &excerpt.source_anchors {
        let destination = if excerpt.local_anchors.contains(anchor) {
            format!("#{}--{anchor}", occurrence.0)
        } else {
            let mut url = excerpt.original_url.clone();
            url.set_fragment(Some(anchor));
            url.to_string()
        };
        destinations.insert(format!("#{anchor}"), destination.clone());
        destinations.insert(format!("{}#{anchor}", excerpt.original_url), destination);
    }
    visit_resource_urls(excerpt.blocks(), FragmentLinks::Preserve, &mut |source| {
        destinations.insert(source.to_owned(), excerpt.resolve_url(source)?.to_string());
        Ok(())
    })?;
    Ok(FragmentContext {
        namespace: occurrence.0.clone(),
        destinations,
        heading_offset,
    })
}

#[derive(Clone, Copy)]
enum FragmentLinks {
    Preserve,
    Resolve,
}

fn visit_resource_urls(
    blocks: &[berlin_document::Block],
    fragments: FragmentLinks,
    visitor: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    walk_blocks(blocks, &mut |block| {
        if let berlin_document::Block::Figure(figure) = block {
            visitor(&figure.source)?;
        }
        visit_block_inlines(block, &mut |inline| {
            resource_url(inline, fragments).map_or(Ok(()), &mut *visitor)
        })
    })
}

fn resource_url(inline: &berlin_document::Inline, fragments: FragmentLinks) -> Option<&str> {
    use berlin_document::Inline;
    match inline {
        Inline::Image { source, .. } => Some(source),
        Inline::Git(link) => link.resolved.as_ref().map(|target| target.path.as_str()),
        Inline::Link { destination, .. }
            if (matches!(fragments, FragmentLinks::Resolve) || !destination.starts_with('#'))
                && !destination.starts_with("mailto:")
                && !destination.starts_with("tel:") =>
        {
            Some(destination)
        }
        _ => None,
    }
}
