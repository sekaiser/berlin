//! Reference integrity for named code listings and their exported line anchors.

use crate::{Block, CodeBlock, DocumentValidationError, Inline};
use std::collections::HashSet;

pub(super) fn validate(blocks: &[Block]) -> Result<HashSet<String>, DocumentValidationError> {
    let mut ids = HashSet::new();
    let mut prefixes = Vec::new();
    let mut links = Vec::new();
    collect(blocks, &mut ids, &mut prefixes, &mut links)?;
    for link in links {
        if let Some(target) = link.strip_prefix('#')
            && (target.starts_with("org-coderef--")
                || prefixes
                    .iter()
                    .any(|prefix| target.starts_with(&format!("{prefix}-"))))
            && !ids.contains(target)
        {
            return Err(invalid(format!("unknown line anchor '{target}'")));
        }
    }
    Ok(ids)
}

fn invalid(message: String) -> DocumentValidationError {
    DocumentValidationError::InvalidCodeReference(message)
}

fn insert(ids: &mut HashSet<String>, id: &str) -> Result<(), DocumentValidationError> {
    if !ids.insert(id.into()) {
        return Err(invalid(format!("duplicate anchor '{id}'")));
    }
    Ok(())
}

fn identifier(id: &str) -> Result<(), DocumentValidationError> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
    {
        return Err(invalid(format!(
            "anchor '{id}' must use letters, digits, '-', '_', '.', or ':'"
        )));
    }
    Ok(())
}

fn collect<'a>(
    blocks: &'a [Block],
    ids: &mut HashSet<String>,
    prefixes: &mut Vec<&'a str>,
    links: &mut Vec<&'a str>,
) -> Result<(), DocumentValidationError> {
    for block in blocks {
        collect_block_anchors(block, ids, prefixes)?;
        for passage in block.inline_passages() {
            inline_links(passage, links);
        }
        for children in block.child_blocks() {
            collect(children, ids, prefixes, links)?;
        }
    }
    Ok(())
}

fn collect_block_anchors<'a>(
    block: &'a Block,
    ids: &mut HashSet<String>,
    prefixes: &mut Vec<&'a str>,
) -> Result<(), DocumentValidationError> {
    match block {
        Block::Equation(equation) => {
            identifier(&equation.id.0)?;
            insert(ids, &equation.id.0)
        }
        Block::Code(code) => collect_listing_anchors(code, ids, prefixes),
        Block::Section { id, .. } | Block::Component { id, .. } => insert(ids, &id.0),
        Block::Heading { id: Some(id), .. } => insert(ids, id),
        Block::FootnoteDefinition { name, .. } => insert(ids, &format!("fn-{name}")),
        _ => Ok(()),
    }
}

fn collect_listing_anchors<'a>(
    code: &'a CodeBlock,
    ids: &mut HashSet<String>,
    prefixes: &mut Vec<&'a str>,
) -> Result<(), DocumentValidationError> {
    let references = &code.references;
    if let Some(id) = &references.id {
        identifier(id)?;
        insert(ids, id)?;
    }
    let count = code.value.lines().count();
    validate_highlights(code, count)?;
    let end = references
        .first_line
        .checked_add(count)
        .filter(|_| references.first_line != 0)
        .ok_or_else(|| invalid("line numbering is zero or overflows".into()))?;
    if let Some(prefix) = &references.line_anchor_prefix {
        identifier(prefix)?;
        prefixes.push(prefix);
        for line in references.first_line..end {
            insert(ids, &format!("{prefix}-{line}"))?;
        }
    }
    Ok(())
}

fn validate_highlights(code: &CodeBlock, count: usize) -> Result<(), DocumentValidationError> {
    for range in &code.highlights {
        if range.start == 0 || range.start > range.end || range.end > count {
            return Err(invalid(format!(
                "highlight range {}-{} is outside this {count}-line listing",
                range.start, range.end
            )));
        }
    }
    Ok(())
}

fn inline_links<'a>(inlines: &'a [Inline], links: &mut Vec<&'a str>) {
    for inline in inlines {
        match inline {
            Inline::Link {
                destination,
                content,
                ..
            } => {
                links.push(destination);
                inline_links(content, links);
            }
            Inline::Emphasis { content }
            | Inline::Strong { content }
            | Inline::CrossReference { content, .. }
            | Inline::Strikethrough { content } => inline_links(content, links),
            Inline::Image { description, .. } => inline_links(description, links),
            _ => {}
        }
    }
}
