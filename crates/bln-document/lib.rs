//! Channel-neutral document values and their publication-time invariants.
//!
//! Parsers and scripts may assemble mutable [`Document`] values, but every value must pass
//! [`Document::validate`] before it crosses into a publishable collection.

#![deny(clippy::print_stderr)]
#![deny(clippy::print_stdout)]

mod code_references;
mod date;
mod local_references;
mod references;
pub use date::{InvalidPublicationDate, PublicationDate};
pub use references::{DocumentLink, GitDestination, GitReference, ReferenceOccurrence, plain_text};

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub id: ContentId,
    #[serde(default)]
    pub kind: DocumentKind,
    pub metadata: Metadata,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub relations: Vec<Relation>,
    pub provenance: Provenance,
}

impl Document {
    /// Authored semantic anchors validated by the normal source contract.
    /// Generated presentation anchors are deliberately not stable selectors.
    pub fn anchor_ids(&self) -> Result<std::collections::HashSet<String>, DocumentValidationError> {
        code_references::validate(&self.blocks)
    }

    pub fn validate(&self) -> Result<(), DocumentValidationError> {
        validate_identifier("content ID", &self.id.0)?;
        validate_metadata(&self.metadata)?;
        validate_provenance(&self.provenance)?;
        self.relations.iter().try_for_each(validate_relation)?;
        validate_blocks(&self.blocks)?;
        let anchors = code_references::validate(&self.blocks)?;
        references::validate(self, anchors)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DocumentValidationError {
    #[error("{field} must not be empty or contain control characters (got '{value}')")]
    InvalidIdentifier { field: &'static str, value: String },
    #[error("{field} must not be empty")]
    EmptyValue { field: &'static str, value: String },
    #[error("heading level must be between 1 and 6, got {0}")]
    InvalidHeadingLevel(u8),
    #[error("source hash must be a 64-character hexadecimal SHA-256 digest, got '{0}'")]
    InvalidSourceHash(String),
    #[error("invalid code reference: {0}")]
    InvalidCodeReference(String),
    #[error("invalid document reference: {0}")]
    InvalidDocumentReference(String),
    #[error("invalid local reference: {0}")]
    InvalidLocalReference(String),
}

fn validate_identifier(field: &'static str, value: &str) -> Result<(), DocumentValidationError> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(DocumentValidationError::InvalidIdentifier {
            field,
            value: value.into(),
        });
    }
    Ok(())
}

fn validate_metadata(metadata: &Metadata) -> Result<(), DocumentValidationError> {
    if let Some(preview) = &metadata.preview {
        validate_identifier("preview source", &preview.source)?;
        validate_non_empty("preview alternative text", &preview.alt)?;
    }
    metadata
        .tags
        .iter()
        .try_for_each(|tag| validate_non_empty("tag", tag))
}

fn validate_provenance(provenance: &Provenance) -> Result<(), DocumentValidationError> {
    validate_non_empty("provenance source", &provenance.source)?;
    validate_source_hash(&provenance.source_hash)
}

fn validate_relation(relation: &Relation) -> Result<(), DocumentValidationError> {
    validate_non_empty("relation kind", &relation.kind)?;
    validate_identifier("relation target", &relation.target.0)
}

fn validate_non_empty(field: &'static str, value: &str) -> Result<(), DocumentValidationError> {
    if value.trim().is_empty() {
        return Err(DocumentValidationError::EmptyValue {
            field,
            value: value.into(),
        });
    }

    Ok(())
}

fn validate_source_hash(source_hash: &str) -> Result<(), DocumentValidationError> {
    if source_hash.len() != 64 || !source_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(DocumentValidationError::InvalidSourceHash(
            source_hash.into(),
        ));
    }

    Ok(())
}

fn validate_blocks(blocks: &[Block]) -> Result<(), DocumentValidationError> {
    for block in blocks {
        validate_block_identity(block)?;
        block.inline_passages().try_for_each(validate_inlines)?;
        block.child_blocks().try_for_each(validate_blocks)?;
    }
    Ok(())
}

fn validate_block_identity(block: &Block) -> Result<(), DocumentValidationError> {
    match block {
        Block::Math { tex } => validate_non_empty("math expression", tex),
        Block::Equation(equation) => validate_equation(equation),
        Block::Heading { level, .. } => validate_heading_level(*level),
        Block::Section { id, level, .. } => {
            validate_identifier("section ID", &id.0)?;
            validate_heading_level(*level)
        }
        Block::Component { id, name, .. } => {
            validate_identifier("component ID", &id.0)?;
            validate_non_empty("component name", name)
        }
        _ => Ok(()),
    }
}

fn validate_equation(equation: &Equation) -> Result<(), DocumentValidationError> {
    validate_identifier("equation ID", &equation.id.0)?;
    validate_identifier("equation number", &equation.number)?;
    validate_non_empty("math expression", &equation.tex)
}

fn validate_inlines(inlines: &[Inline]) -> Result<(), DocumentValidationError> {
    inlines.iter().try_for_each(|inline| match inline {
        Inline::Math { tex } => validate_non_empty("math expression", tex),
        Inline::Emphasis { content }
        | Inline::Strong { content }
        | Inline::Strikethrough { content }
        | Inline::CrossReference { content, .. }
        | Inline::Link { content, .. } => validate_inlines(content),
        Inline::DocumentLink(link) => validate_inlines(&link.content),
        Inline::Git(link) => validate_inlines(&link.content),
        Inline::Image { description, .. } => validate_inlines(description),
        _ => Ok(()),
    })
}

fn validate_heading_level(level: u8) -> Result<(), DocumentValidationError> {
    if !(1..=6).contains(&level) {
        return Err(DocumentValidationError::InvalidHeadingLevel(level));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContentId(pub String);

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    #[default]
    Article,
    Guide,
    Note,
    SocialPost,
    Custom(String),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComponentId(pub String);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Relation {
    pub kind: String,
    pub target: ContentId,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    /// Optional content-owned artwork used when presenting this document in collections.
    #[serde(default)]
    pub preview: Option<Preview>,
    pub title: Option<String>,
    /// Optional stable website slug; independent of the title and content ID.
    #[serde(default)]
    pub slug: Option<String>,
    /// Former website slugs redirected directly to `slug` during publication.
    #[serde(default)]
    pub previous_slugs: Vec<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub published: Option<PublicationDate>,
    pub modified: Option<PublicationDate>,
    pub tags: Vec<String>,
    pub draft: bool,
    /// Author opt-in to a discussion; provider configuration belongs to the website.
    #[serde(default)]
    pub comments: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    pub source: String,
    pub alt: String,
    pub width: std::num::NonZeroU32,
    pub height: std::num::NonZeroU32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    pub source: String,
    pub source_format: SourceFormat,
    pub source_hash: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Org,
    Markdown,
    Latex,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// A numbered display with identity independent of its output channel.
    Equation(Equation),
    /// Display mathematics; TeX is retained independently of its HTML projection.
    Math {
        tex: String,
    },
    Paragraph {
        content: Vec<Inline>,
    },
    Heading {
        level: u8,
        id: Option<String>,
        content: Vec<Inline>,
    },
    BlockQuote {
        blocks: Vec<Block>,
    },
    List(List),
    Code(CodeBlock),
    Figure(Figure),
    Html {
        value: String,
    },
    Table(Table),
    ThematicBreak,
    FootnoteDefinition {
        name: String,
        blocks: Vec<Block>,
    },
    Section {
        id: ComponentId,
        #[serde(default = "default_section_level")]
        level: u8,
        role: Option<String>,
        title: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Component {
        id: ComponentId,
        name: String,
        properties: BTreeMap<String, PropertyValue>,
        blocks: Vec<Block>,
    },
}

impl Block {
    /// Child block groups in source order. Each list item owns a group.
    pub fn child_blocks(&self) -> impl Iterator<Item = &[Block]> {
        let (blocks, items) = match self {
            Self::Section { blocks, .. }
            | Self::Component { blocks, .. }
            | Self::BlockQuote { blocks }
            | Self::FootnoteDefinition { blocks, .. } => (Some(blocks.as_slice()), &[][..]),
            Self::List(list) => (None, list.items.as_slice()),
            _ => (None, &[][..]),
        };
        blocks
            .into_iter()
            .chain(items.iter().map(|item| item.blocks.as_slice()))
    }

    /// Passages owned directly by this block, including table cells.
    pub fn inline_passages(&self) -> impl Iterator<Item = &[Inline]> {
        let (passage, rows) = match self {
            Self::Paragraph { content } | Self::Heading { content, .. } => {
                (Some(content.as_slice()), &[][..])
            }
            Self::Section { title, .. } => (Some(title.as_slice()), &[][..]),
            Self::Code(code) => (code.caption.as_deref(), &[][..]),
            Self::Table(table) => (None, table.rows.as_slice()),
            _ => (None, &[][..]),
        };
        passage.into_iter().chain(
            rows.iter()
                .flat_map(|row| row.cells.iter().map(Vec::as_slice)),
        )
    }
    /// Mutable child block groups in source order. Each list item owns a group.
    pub fn child_blocks_mut(&mut self) -> impl Iterator<Item = &mut [Block]> {
        let (blocks, items) = match self {
            Self::Section { blocks, .. }
            | Self::Component { blocks, .. }
            | Self::BlockQuote { blocks }
            | Self::FootnoteDefinition { blocks, .. } => (Some(blocks.as_mut_slice()), &mut [][..]),
            Self::List(list) => (None, list.items.as_mut_slice()),
            _ => (None, &mut [][..]),
        };
        blocks
            .into_iter()
            .chain(items.iter_mut().map(|item| item.blocks.as_mut_slice()))
    }

    /// Mutable passages owned directly by this block, including table cells.
    pub fn inline_passages_mut(&mut self) -> impl Iterator<Item = &mut Vec<Inline>> {
        let (passage, rows) = match self {
            Self::Paragraph { content } | Self::Heading { content, .. } => {
                (Some(content), &mut [][..])
            }
            Self::Section { title, .. } => (Some(title), &mut [][..]),
            Self::Code(code) => (code.caption.as_mut(), &mut [][..]),
            Self::Table(table) => (None, table.rows.as_mut_slice()),
            _ => (None, &mut [][..]),
        };
        passage
            .into_iter()
            .chain(rows.iter_mut().flat_map(|row| row.cells.iter_mut()))
    }
}

/// A source-assigned number, not a renderer-generated counter. Importers retain
/// the paper's numbering (including values such as `2.1` or `3a`) across channels.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Equation {
    pub id: ComponentId,
    pub number: String,
    /// Mathematical TeX only; labels and references belong to document structure.
    pub tex: String,
}

fn default_section_level() -> u8 {
    2
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PropertyValue {
    Text(String),
    Integer(i64),
    Boolean(bool),
    List(Vec<PropertyValue>),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub ordered: bool,
    pub start: Option<usize>,
    pub tight: bool,
    pub items: Vec<ListItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CodeBlock {
    pub language: Option<String>,
    pub value: String,
    #[serde(default)]
    pub references: CodeReferences,
    /// Caption content belongs to this listing, independent of its output channel.
    #[serde(default)]
    pub caption: Option<Vec<Inline>>,
    /// One-based source-line ranges, independent of displayed line numbering.
    #[serde(default)]
    pub highlights: Vec<CodeLineRange>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CodeLineRange {
    pub start: usize,
    pub end: usize,
}

/// Author-assigned listing identity and exported line-reference coordinates.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeReferences {
    pub id: Option<String>,
    pub line_anchor_prefix: Option<String>,
    pub first_line: usize,
}

impl Default for CodeReferences {
    fn default() -> Self {
        Self {
            id: None,
            line_anchor_prefix: None,
            first_line: 1,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub source: String,
    pub caption: Option<String>,
    /// Authored alternative text; distinct from a possibly HTML-formatted caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub alignments: Vec<TableAlignment>,
    pub rows: Vec<TableRow>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableAlignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    pub header: bool,
    pub cells: Vec<Vec<Inline>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Inline {
    /// A checked link to a semantic anchor in this document. The label is
    /// explicit so an importer can retain the source's numbering and wording.
    CrossReference {
        target: ComponentId,
        content: Vec<Inline>,
    },
    /// Inline mathematics, not Markdown emphasis or escaped HTML.
    Math {
        tex: String,
    },
    Text {
        value: String,
    },
    Emphasis {
        content: Vec<Inline>,
    },
    Strong {
        content: Vec<Inline>,
    },
    Strikethrough {
        content: Vec<Inline>,
    },
    Code {
        value: String,
    },
    Link {
        destination: String,
        title: Option<String>,
        content: Vec<Inline>,
    },
    DocumentLink(DocumentLink),
    Git(Box<GitReference>),
    Image {
        source: String,
        title: Option<String>,
        description: Vec<Inline>,
    },
    Html {
        value: String,
    },
    SoftBreak,
    LineBreak,
    FootnoteReference {
        name: String,
    },
}

impl Inline {
    /// Nested markup that can be changed when resolving authoring references.
    pub fn child_inlines_mut(&mut self) -> Option<&mut Vec<Inline>> {
        match self {
            Self::CrossReference { content, .. }
            | Self::Emphasis { content }
            | Self::Strong { content }
            | Self::Strikethrough { content }
            | Self::Link { content, .. } => Some(content),
            Self::DocumentLink(link) => Some(&mut link.content),
            Self::Git(link) => Some(&mut link.content),
            _ => None,
        }
    }

    /// Nested markup rendered inline. An image description has its own plain-text projection.
    pub fn child_inlines(&self) -> Option<&[Inline]> {
        match self {
            Self::CrossReference { content, .. }
            | Self::Emphasis { content }
            | Self::Strong { content }
            | Self::Strikethrough { content }
            | Self::Link { content, .. } => Some(content),
            Self::DocumentLink(link) => Some(&link.content),
            Self::Git(link) => Some(&link.content),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        Document {
            id: ContentId("article-1".into()),
            kind: DocumentKind::Article,
            metadata: Metadata {
                published: Some("2026-09-06".parse().unwrap()),
                ..Metadata::default()
            },
            blocks: Vec::new(),
            relations: Vec::new(),
            provenance: Provenance {
                source: "file:///content/article.md".into(),
                source_format: SourceFormat::Markdown,
                source_hash: "0".repeat(64),
            },
        }
    }

    #[test]
    fn validates_semantic_invariants() {
        assert_eq!(document().validate(), Ok(()));

        let mut invalid = document();
        invalid.id = ContentId(String::new());
        assert!(matches!(
            invalid.validate(),
            Err(DocumentValidationError::InvalidIdentifier {
                field: "content ID",
                ..
            })
        ));

        let mut invalid = document();
        invalid.blocks.push(Block::Section {
            id: ComponentId("section".into()),
            level: 7,
            role: None,
            title: Vec::new(),
            blocks: Vec::new(),
        });
        assert_eq!(
            invalid.validate(),
            Err(DocumentValidationError::InvalidHeadingLevel(7))
        );
    }
}
