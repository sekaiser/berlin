//! Rhai access to Berlin's semantic document model.
//!
//! This module owns the adapter types and API manifest exposed to document
//! mapper functions. It also applies section mappers recursively while keeping
//! Berlin's document representation out of Rhai-specific code elsewhere.

use berlin_document::Block;
use berlin_document::Document;
use berlin_document::Inline;
use rhai::Dynamic;
use rhai::Engine;
use rhai::EvalAltResult;
use rhai::FnPtr;
use rhai::ImmutableString;
use rhai::NativeCallContext;

#[derive(Clone)]
pub(super) struct ScriptDocument(Document);

impl ScriptDocument {
    pub(super) fn new(document: Document) -> Self {
        Self(document)
    }

    pub(super) fn into_document(self) -> Document {
        self.0
    }

    fn id(&mut self) -> String {
        self.0.id.0.clone()
    }

    fn title(&mut self) -> String {
        self.0.metadata.title.clone().unwrap_or_default()
    }

    fn set_title(&mut self, title: ImmutableString) {
        self.0.metadata.title = Some(title.into());
    }

    fn description(&mut self) -> String {
        self.0.metadata.description.clone().unwrap_or_default()
    }

    fn set_description(&mut self, description: ImmutableString) {
        self.0.metadata.description = Some(description.into());
    }

    fn draft(&mut self) -> bool {
        self.0.metadata.draft
    }

    fn set_draft(&mut self, draft: bool) {
        self.0.metadata.draft = draft;
    }

    fn tags(&mut self) -> rhai::Array {
        self.0
            .metadata
            .tags
            .iter()
            .cloned()
            .map(Dynamic::from)
            .collect()
    }

    fn add_tag(&mut self, tag: ImmutableString) {
        let tag = tag.to_string();
        if !self.0.metadata.tags.contains(&tag) {
            self.0.metadata.tags.push(tag);
        }
    }

    fn remove_tag(&mut self, tag: ImmutableString) {
        self.0
            .metadata
            .tags
            .retain(|candidate| candidate != tag.as_str());
    }
}

#[derive(Clone)]
struct ScriptSection {
    id: berlin_document::ComponentId,
    level: u8,
    role: Option<String>,
    title: Vec<Inline>,
    blocks: Vec<Block>,
}

impl ScriptSection {
    fn id(&mut self) -> String {
        self.id.0.clone()
    }

    fn level(&mut self) -> i64 {
        i64::from(self.level)
    }

    fn role(&mut self) -> String {
        self.role.clone().unwrap_or_default()
    }

    fn set_role(&mut self, role: ImmutableString) {
        self.role = (!role.is_empty()).then(|| role.into());
    }

    fn title(&mut self) -> String {
        inline_plain_text(&self.title)
    }

    fn set_title(&mut self, title: ImmutableString) {
        self.title = vec![Inline::Text {
            value: title.into(),
        }];
    }
}

pub(super) fn register_document_api(engine: &mut Engine) {
    engine.register_type_with_name::<ScriptDocument>("Document");
    engine.register_get("id", ScriptDocument::id);
    engine.register_get("title", ScriptDocument::title);
    engine.register_set("title", ScriptDocument::set_title);
    engine.register_get("description", ScriptDocument::description);
    engine.register_set("description", ScriptDocument::set_description);
    engine.register_get("draft", ScriptDocument::draft);
    engine.register_set("draft", ScriptDocument::set_draft);
    engine.register_get("tags", ScriptDocument::tags);
    engine.register_fn("add_tag", ScriptDocument::add_tag);
    engine.register_fn("remove_tag", ScriptDocument::remove_tag);

    engine.register_type_with_name::<ScriptSection>("Section");
    engine.register_get("id", ScriptSection::id);
    engine.register_get("level", ScriptSection::level);
    engine.register_get("role", ScriptSection::role);
    engine.register_set("role", ScriptSection::set_role);
    engine.register_get("title", ScriptSection::title);
    engine.register_set("title", ScriptSection::set_title);
    engine.register_fn("map_sections", map_document_sections);
}

fn map_document_sections(
    context: NativeCallContext,
    mut document: ScriptDocument,
    mapper: FnPtr,
) -> Result<ScriptDocument, Box<EvalAltResult>> {
    map_sections(&context, &mapper, &mut document.0.blocks)?;
    Ok(document)
}

fn map_sections(
    context: &NativeCallContext<'_>,
    mapper: &FnPtr,
    blocks: &mut [Block],
) -> Result<(), Box<EvalAltResult>> {
    for block in blocks {
        block
            .child_blocks_mut()
            .try_for_each(|children| map_sections(context, mapper, children))?;
        map_section(context, mapper, block)?;
    }
    Ok(())
}

fn map_section(
    context: &NativeCallContext<'_>,
    mapper: &FnPtr,
    block: &mut Block,
) -> Result<(), Box<EvalAltResult>> {
    let Block::Section {
        id,
        level,
        title,
        role,
        blocks,
    } = block
    else {
        return Ok(());
    };
    let section = ScriptSection {
        id: berlin_document::ComponentId(std::mem::take(&mut id.0)),
        level: *level,
        role: role.take(),
        title: std::mem::take(title),
        blocks: std::mem::take(blocks),
    };
    let section = mapper.call_within_context::<ScriptSection>(context, (section,))?;
    *block = Block::Section {
        id: section.id,
        level: section.level,
        role: section.role,
        title: section.title,
        blocks: section.blocks,
    };
    Ok(())
}

fn inline_plain_text(inlines: &[Inline]) -> String {
    let mut text = String::new();
    append_title_inlines(inlines, &mut text);
    text
}

fn append_title_inlines(inlines: &[Inline], text: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Math { tex } => text.push_str(tex),
            Inline::Text { value } | Inline::Code { value } | Inline::Html { value } => {
                text.push_str(value)
            }
            Inline::SoftBreak | Inline::LineBreak => text.push(' '),
            Inline::FootnoteReference { name } => text.push_str(name),
            Inline::Image { description, .. } => append_title_inlines(description, text),
            _ => {
                if let Some(content) = inline.child_inlines() {
                    append_title_inlines(content, text);
                }
            }
        }
    }
}
