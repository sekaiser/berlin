//! Checked within-document references. Ordinary authored URLs remain ordinary links.

use std::collections::HashSet;

use crate::{ComponentId, Document, DocumentValidationError, Inline, plain_text};

pub(super) fn validate(
    document: &Document,
    anchors: &HashSet<String>,
) -> Result<(), DocumentValidationError> {
    let mut result = Ok(());
    super::references::visit_passages(&document.blocks, None, &mut |content, _| {
        if result.is_ok() {
            result = validate_inlines(content, anchors, false);
        }
    });
    result
}

fn validate_inlines(
    inlines: &[Inline],
    anchors: &HashSet<String>,
    inside_link: bool,
) -> Result<(), DocumentValidationError> {
    for inline in inlines {
        validate_inline(inline, anchors, inside_link)?;
    }
    Ok(())
}

fn validate_inline(
    inline: &Inline,
    anchors: &HashSet<String>,
    inside_link: bool,
) -> Result<(), DocumentValidationError> {
    match inline {
        Inline::CrossReference { target, content } => {
            validate_cross_reference(target, content, anchors, inside_link)?;
            validate_inlines(content, anchors, true)
        }
        Inline::Link { content, .. } => validate_link(content, anchors, inside_link),
        Inline::DocumentLink(link) => validate_link(&link.content, anchors, inside_link),
        Inline::Git(link) => validate_link(&link.content, anchors, inside_link),
        Inline::Image { description, .. } => validate_inlines(description, anchors, inside_link),
        _ => inline.child_inlines().map_or(Ok(()), |content| {
            validate_inlines(content, anchors, inside_link)
        }),
    }
}

fn validate_cross_reference(
    target: &ComponentId,
    content: &[Inline],
    anchors: &HashSet<String>,
    inside_link: bool,
) -> Result<(), DocumentValidationError> {
    if inside_link {
        return Err(invalid(
            "a cross-reference cannot be nested in another link",
        ));
    }
    // Fragments must be directly representable as HTML anchors.
    if target.0.is_empty()
        || !target
            .0
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
    {
        return Err(invalid(format!("invalid target '{}'", target.0)));
    }
    if !anchors.contains(&target.0) {
        return Err(invalid(format!("unknown target '{}'", target.0)));
    }
    if plain_text(content).trim().is_empty() {
        return Err(invalid(format!("reference to '{}' has no label", target.0)));
    }
    Ok(())
}

fn validate_link(
    content: &[Inline],
    anchors: &HashSet<String>,
    inside_link: bool,
) -> Result<(), DocumentValidationError> {
    if inside_link {
        return Err(invalid("links cannot be nested"));
    }
    validate_inlines(content, anchors, true)
}

fn invalid(message: impl Into<String>) -> DocumentValidationError {
    DocumentValidationError::InvalidLocalReference(message.into())
}
