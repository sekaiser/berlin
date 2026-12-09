//! Explicit projections of supported Pandoc nodes; no raw-TeX or HTML fallback.
mod tables;
use crate::{BibliographyEntry, Error, Labels, Publication, aux::group, unsupported};
use berlin_document::{
    Block, CodeBlock, ComponentId, Document, DocumentKind, Equation, Inline, List, ListItem,
    plain_text,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn import(
    root: Value,
    labels: &Labels,
    bibliography: &[BibliographyEntry],
    mut publication: Publication,
) -> Result<Document, Error> {
    if root["pandoc-api-version"] != serde_json::json!([1, 23, 1, 1]) {
        return Err(unsupported(
            "expected Pandoc API 1.23.1.1 (the pinned paper toolchain)",
        ));
    }
    let mut importer = Importer {
        labels,
        footnotes: Vec::new(),
    };
    let meta = importer.metadata(&root["meta"], &mut publication.metadata)?;
    let mut blocks = vec![Block::Paragraph {
        content: vec![Inline::Link {
            destination: publication.pdf_url,
            title: None,
            content: text("Download the paper (PDF)"),
        }],
    }];
    blocks.extend(importer.abstract_blocks(meta, &mut publication.metadata)?);
    blocks.extend(importer.blocks(array(&root["blocks"])?)?);
    let bibliography_blocks = importer.bibliography(bibliography, &root["pandoc-api-version"])?;
    // These are siblings of the article's sections, not children of its last section.
    blocks = nest_sections(blocks);
    append_section(&mut blocks, "refs", "References", bibliography_blocks);
    append_section(&mut blocks, "paper-footnotes", "Notes", importer.footnotes);
    let document = Document {
        id: publication.id,
        kind: DocumentKind::Article,
        metadata: publication.metadata,
        provenance: publication.provenance,
        relations: vec![],
        blocks,
    };
    document.validate()?;
    verify_preserved_labels(&document, labels)?;
    Ok(document)
}

fn append_section(blocks: &mut Vec<Block>, id: &str, title: &str, children: Vec<Block>) {
    if !children.is_empty() {
        blocks.push(Block::Section {
            id: ComponentId(id.into()),
            level: 2,
            role: None,
            title: text(title),
            blocks: children,
        });
    }
}

fn nonblank_metadata(value: String) -> Result<String, Error> {
    if value.trim().is_empty() {
        return Err(unsupported("empty title or author"));
    }
    Ok(value)
}

fn validate_metadata(meta: &serde_json::Map<String, Value>) -> Result<(), Error> {
    const FIELDS: &[&str] = &[
        "title",
        "author",
        "date",
        "abstract",
        "bibliography",
        "link-citations",
        "references",
    ];
    if let Some(key) = meta.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(unsupported(format!("unsupported paper metadata '{key}'")));
    }
    Ok(())
}

fn abstract_summary(blocks: &[Block]) -> String {
    blocks
        .iter()
        .find_map(|block| match block {
            Block::Paragraph { content } => Some(plain_text(content)),
            _ => None,
        })
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn verify_preserved_labels(document: &Document, labels: &Labels) -> Result<(), Error> {
    // Every compiled label must survive projection, not just labels that happen
    // to be referenced by another passage in this paper.
    for id in labels.references.keys() {
        if !has_id(&document.blocks, id) {
            return Err(unsupported(format!(
                "compiled label '{id}' was not preserved"
            )));
        }
    }
    for id in labels.citations.keys() {
        if !has_id(&document.blocks, &format!("ref-{id}")) {
            return Err(unsupported(format!(
                "bibliography entry '{id}' was not preserved"
            )));
        }
    }
    Ok(())
}

fn has_id(blocks: &[Block], target: &str) -> bool {
    blocks.iter().any(|block| match block {
        Block::Equation(equation) => equation.id.0 == target,
        Block::Section { id, blocks, .. } | Block::Component { id, blocks, .. } => {
            id.0 == target || has_id(blocks, target)
        }
        Block::BlockQuote { blocks } | Block::FootnoteDefinition { blocks, .. } => {
            has_id(blocks, target)
        }
        Block::List(list) => list.items.iter().any(|item| has_id(&item.blocks, target)),
        _ => false,
    })
}

struct Importer<'a> {
    labels: &'a Labels,
    footnotes: Vec<Block>,
}

type Projection<'a, T> = fn(&mut Importer<'a>, &Value) -> Result<Vec<T>, Error>;

impl<'a> Importer<'a> {
    fn project<T>(
        &mut self,
        node: &Value,
        kind: &str,
        projections: &[(&str, Projection<'a, T>)],
    ) -> Result<Vec<T>, Error> {
        let name = tag(node)?;
        let (_, project) = projections
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .ok_or_else(|| unsupported(format!("{kind} '{name}'")))?;
        project(self, &node["c"])
    }

    fn metadata<'meta>(
        &mut self,
        metadata: &'meta Value,
        output: &mut berlin_document::Metadata,
    ) -> Result<&'meta serde_json::Map<String, Value>, Error> {
        let meta = metadata
            .as_object()
            .ok_or_else(|| unsupported("missing paper metadata"))?;
        validate_metadata(meta)?;
        output.title = Some(self.meta_text(&metadata["title"])?);
        output.authors = array(&metadata["author"]["c"])?
            .iter()
            .map(|author| self.meta_text(author))
            .collect::<Result<_, _>>()?;
        Ok(meta)
    }

    fn abstract_blocks(
        &mut self,
        meta: &serde_json::Map<String, Value>,
        output: &mut berlin_document::Metadata,
    ) -> Result<Vec<Block>, Error> {
        let mut blocks = Vec::new();
        if let Some(value) = meta.get("abstract") {
            if tag(value)? != "MetaBlocks" {
                return Err(unsupported("unsupported abstract metadata"));
            }
            blocks = self.blocks(array(&value["c"])?)?;
            if output.description.is_none() {
                output.description = Some(abstract_summary(&blocks));
            }
        }
        output.description.get_or_insert_default();
        Ok(blocks)
    }

    fn bibliography(
        &mut self,
        entries: &[BibliographyEntry],
        version: &Value,
    ) -> Result<Vec<Block>, Error> {
        entries
            .iter()
            .map(|entry| self.bibliography_entry(entry, version))
            .collect()
    }

    fn bibliography_entry(
        &mut self,
        entry: &BibliographyEntry,
        version: &Value,
    ) -> Result<Block, Error> {
        let number = self.labels.citation(&entry.key)?;
        let ast: Value = serde_json::from_str(&entry.pandoc_json)?;
        if &ast["pandoc-api-version"] != version {
            return Err(unsupported("bibliography API version differs from paper"));
        }
        let mut item = self.blocks(array(&ast["blocks"])?)?;
        let Some(Block::Paragraph { content }) = item.first_mut() else {
            return Err(unsupported("bibliography entry must start with prose"));
        };
        content.splice(0..0, text(&format!("[{number}] ")));
        Ok(Block::Component {
            id: ComponentId(format!("ref-{}", entry.key)),
            name: "bibliography-entry".into(),
            properties: BTreeMap::new(),
            blocks: item,
        })
    }

    fn meta_text(&mut self, node: &Value) -> Result<String, Error> {
        let value = match tag(node)? {
            "MetaString" => string(&node["c"])?.to_owned(),
            "MetaInlines" => plain_text(&self.inlines(array(&node["c"])?)?),
            other => return Err(unsupported(format!("metadata node '{other}'"))),
        };
        nonblank_metadata(value)
    }

    fn blocks(&mut self, nodes: &[Value]) -> Result<Vec<Block>, Error> {
        let mut blocks = Vec::new();
        for node in nodes {
            blocks.extend(self.block(node)?);
        }
        Ok(blocks)
    }

    const BLOCK_PROJECTIONS: [(&'static str, Projection<'a, Block>); 12] = [
        ("Para", |importer, content| {
            importer.paragraph(array(content)?)
        }),
        ("Plain", |importer, content| {
            importer.paragraph(array(content)?)
        }),
        ("Header", Self::heading),
        ("BlockQuote", |importer, content| {
            Ok(vec![Block::BlockQuote {
                blocks: importer.blocks(array(content)?)?,
            }])
        }),
        ("BulletList", |importer, content| {
            Ok(vec![Block::List(importer.list(array(content)?, None)?)])
        }),
        ("OrderedList", Self::ordered_list),
        ("CodeBlock", Self::code_block),
        ("HorizontalRule", |_, _| Ok(vec![Block::ThematicBreak])),
        ("RawBlock", Self::raw_block),
        ("Div", Self::div),
        ("Table", Self::table),
        ("Figure", Self::figure),
    ];

    fn block(&mut self, node: &Value) -> Result<Vec<Block>, Error> {
        self.project(node, "block", &Self::BLOCK_PROJECTIONS)
    }

    fn heading(&mut self, c: &Value) -> Result<Vec<Block>, Error> {
        let [level, attr, title] = parts(c)?;
        let level = level
            .as_u64()
            .filter(|n| (1..=4).contains(n))
            .ok_or_else(|| unsupported("only chapter through subsubsection are supported"))?
            as u8;
        let id = attr_id(attr)?;
        let label = self.labels.reference(id)?;
        if !matches!(
            label.kind.as_str(),
            "chapter" | "section" | "subsection" | "subsubsection"
        ) {
            return Err(unsupported("section label has the wrong kind"));
        }
        let mut content = text(&format!("{}. ", label.number));
        content.extend(self.inlines(array(title)?)?);
        Ok(vec![Block::Heading {
            level: level + 1,
            id: Some(id.into()),
            content,
        }])
    }

    fn ordered_list(&mut self, c: &Value) -> Result<Vec<Block>, Error> {
        let [attrs, items] = parts(c)?;
        let [start, style, delimiter] = parts(attrs)?;
        if !matches!(tag(style)?, "Decimal" | "DefaultStyle")
            || !matches!(tag(delimiter)?, "Period" | "DefaultDelim")
        {
            return Err(unsupported("non-decimal ordered list"));
        }
        let start = start
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| unsupported("invalid list start"))?;
        Ok(vec![Block::List(self.list(array(items)?, Some(start))?)])
    }

    fn code_block(&mut self, c: &Value) -> Result<Vec<Block>, Error> {
        let [attrs, value] = parts(c)?;
        let id = attr_id(attrs)?;
        Ok(vec![Block::Code(CodeBlock {
            language: None,
            value: string(value)?.into(),
            caption: None,
            highlights: vec![],
            references: berlin_document::CodeReferences {
                id: (!id.is_empty()).then(|| id.into()),
                ..Default::default()
            },
        })])
    }

    fn raw_block(&mut self, c: &Value) -> Result<Vec<Block>, Error> {
        let [format, value] = parts(c)?;
        if string(format)? != "latex"
            || ![
                r"\maketitle",
                r"\centering",
                r"\clearpage",
                r"\newpage",
                r"\bibliographystyle{plain}",
                r"\bibliographystyle{unsrt}",
                r"\bibliographystyle{abbrv}",
                r"\bibliographystyle{alpha}",
            ]
            .contains(&string(value)?.trim())
        {
            return Err(unsupported(format!("raw block: {c}")));
        }
        Ok(vec![])
    }

    fn list(&mut self, items: &[Value], start: Option<usize>) -> Result<List, Error> {
        Ok(List {
            ordered: start.is_some(),
            start,
            tight: false,
            items: items
                .iter()
                .map(|item| {
                    Ok(ListItem {
                        checked: None,
                        blocks: self.blocks(array(item)?)?,
                    })
                })
                .collect::<Result<_, Error>>()?,
        })
    }

    fn paragraph(&mut self, nodes: &[Value]) -> Result<Vec<Block>, Error> {
        let mut blocks = Vec::new();
        let mut content = Vec::new();
        for node in nodes {
            if tag(node)? == "Math" && tag(&node["c"][0])? == "DisplayMath" {
                flush_paragraph(&mut content, &mut blocks);
                blocks.push(self.equation(string(&node["c"][1])?)?);
            } else {
                content.extend(self.inline(node)?);
            }
        }
        flush_paragraph(&mut content, &mut blocks);
        Ok(blocks)
    }

    fn equation(&self, tex: &str) -> Result<Block, Error> {
        if let Some((before, after)) = tex.split_once(r"\label") {
            let (id, after) = group(after)?;
            if after.contains(r"\label") {
                return Err(unsupported("multiple labels in one equation"));
            }
            let label = self.labels.reference(id)?;
            if label.kind != "equation" {
                return Err(unsupported("equation label has the wrong kind"));
            }
            let tex = format!("{before}{after}").trim().to_owned();
            berlin_math::render(&tex, berlin_math::DisplayMode::Block)?;
            Ok(Block::Equation(Equation {
                id: ComponentId(id.into()),
                number: label.number.clone(),
                tex,
            }))
        } else {
            berlin_math::render(tex, berlin_math::DisplayMode::Block)?;
            Ok(Block::Math { tex: tex.into() })
        }
    }

    fn inlines(&mut self, nodes: &[Value]) -> Result<Vec<Inline>, Error> {
        let mut inlines = Vec::new();
        for node in nodes {
            inlines.extend(self.inline(node)?);
        }
        Ok(inlines)
    }

    const INLINE_PROJECTIONS: [(&'static str, Projection<'a, Inline>); 15] = [
        ("Str", |_, content| string(content).map(text)),
        ("Space", |_, _| Ok(text(" "))),
        ("SoftBreak", |_, _| Ok(vec![Inline::SoftBreak])),
        ("LineBreak", |_, _| Ok(vec![Inline::LineBreak])),
        ("Emph", |importer, content| {
            Ok(vec![Inline::Emphasis {
                content: importer.inlines(array(content)?)?,
            }])
        }),
        ("Strong", |importer, content| {
            Ok(vec![Inline::Strong {
                content: importer.inlines(array(content)?)?,
            }])
        }),
        ("Strikeout", |importer, content| {
            Ok(vec![Inline::Strikethrough {
                content: importer.inlines(array(content)?)?,
            }])
        }),
        ("Math", Self::inline_math),
        ("Code", Self::inline_code),
        ("Image", Self::inline_image),
        ("Span", Self::inline_span),
        ("Link", Self::inline_link),
        ("RawInline", Self::raw_inline),
        ("Cite", Self::citations),
        ("Note", Self::inline_note),
    ];

    fn inline(&mut self, node: &Value) -> Result<Vec<Inline>, Error> {
        self.project(node, "inline", &Self::INLINE_PROJECTIONS)
    }

    fn inline_math(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [kind, tex] = parts(c)?;
        if tag(kind)? != "InlineMath" {
            return Err(unsupported("display math inside inline formatting"));
        }
        let tex = string(tex)?;
        berlin_math::render(tex, berlin_math::DisplayMode::Inline)?;
        Ok(vec![Inline::Math { tex: tex.into() }])
    }

    fn inline_code(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [attr, value] = parts(c)?;
        empty_attr(attr)?;
        Ok(vec![Inline::Code {
            value: string(value)?.into(),
        }])
    }

    fn inline_image(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [attr, description, target] = parts(c)?;
        image_attributes(attr)?;
        let (source, title) = image_target(target)?;
        Ok(vec![Inline::Image {
            source: source.into(),
            title: nonempty_title(title),
            description: self.inlines(array(description)?)?,
        }])
    }

    fn inline_span(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [attr, content] = parts(c)?;
        empty_attr(attr)?;
        self.inlines(array(content)?)
    }

    fn inline_link(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [attr, content, target] = parts(c)?;
        empty_attr(attr)?;
        let [destination, title] = parts(target)?;
        let destination = string(destination)?;
        let content = self.inlines(array(content)?)?;
        Ok(vec![link(destination, title, content)?])
    }

    fn raw_inline(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let [format, value] = parts(c)?;
        let value = string(value)?;
        if string(format)? != "latex" {
            return Err(unsupported("non-TeX raw inline"));
        }
        if matches!(value.trim(), r"\clearpage" | r"\newpage") {
            return Ok(vec![Inline::SoftBreak]);
        }
        self.tex_reference(value).map(|reference| vec![reference])
    }

    fn tex_reference(&self, value: &str) -> Result<Inline, Error> {
        let (rest, equation) = [(r"\eqref", true), (r"\ref", false)]
            .into_iter()
            .find_map(|(command, equation)| {
                value.strip_prefix(command).map(|rest| (rest, equation))
            })
            .ok_or_else(|| unsupported(format!("raw inline '{value}'")))?;
        let (id, rest) = group(rest)?;
        if !rest.trim().is_empty() {
            return Err(unsupported(format!("trailing reference data '{value}'")));
        }
        let label = self.labels.reference(id)?;
        if equation && label.kind != "equation" {
            return Err(unsupported("eqref does not target an equation"));
        }
        Ok(Inline::CrossReference {
            target: ComponentId(id.into()),
            content: text(&if equation {
                format!("({})", label.number)
            } else {
                label.number.clone()
            }),
        })
    }

    fn inline_note(&mut self, c: &Value) -> Result<Vec<Inline>, Error> {
        let name = (self.footnotes.len() + 1).to_string();
        // Reserve before recursion so nested notes cannot reuse an ID.
        self.footnotes.push(Block::FootnoteDefinition {
            name: name.clone(),
            blocks: vec![],
        });
        let index = self.footnotes.len() - 1;
        let blocks = self.blocks(array(c)?)?;
        self.footnotes[index] = Block::FootnoteDefinition {
            name: name.clone(),
            blocks,
        };
        Ok(vec![Inline::FootnoteReference { name }])
    }

    fn citations(&mut self, value: &Value) -> Result<Vec<Inline>, Error> {
        let [citations, _formatted] = parts(value)?;
        let mut content = Vec::new();
        for (index, citation) in array(citations)?.iter().enumerate() {
            if index > 0 {
                content.extend(text(", "));
            }
            content.extend(self.citation(citation)?);
        }
        if content.is_empty() {
            return Err(unsupported("empty citation"));
        }
        Ok(content)
    }

    fn citation(&mut self, citation: &Value) -> Result<Vec<Inline>, Error> {
        if tag(&citation["citationMode"])? != "NormalCitation" {
            return Err(unsupported("only normal numeric citations are supported"));
        }
        let mut content = self.inlines(array(&citation["citationPrefix"])?)?;
        let id = string(&citation["citationId"])?;
        let number = self.labels.citation(id)?;
        content.push(Inline::CrossReference {
            target: ComponentId(format!("ref-{id}")),
            content: text(&format!("[{number}]")),
        });
        let suffix = self.inlines(array(&citation["citationSuffix"])?)?;
        append_citation_suffix(&mut content, suffix);
        Ok(content)
    }

    fn div(&mut self, value: &Value) -> Result<Vec<Block>, Error> {
        let [attr, children] = parts(value)?;
        let id = attr_id(attr)?;
        let label = self.labels.reference(id)?;
        if label.kind != "table" {
            return Err(unsupported(format!("unsupported block container '{id}'")));
        }
        let mut blocks = self.blocks(array(children)?)?;
        let caption = text(&format!("Table {}. ", label.number));
        if let Some(Block::Paragraph { content }) = blocks.first_mut() {
            content.splice(0..0, caption);
        } else {
            blocks.insert(0, Block::Paragraph { content: caption });
        }
        Ok(vec![Block::Component {
            id: ComponentId(id.into()),
            name: "paper-table".into(),
            properties: BTreeMap::new(),
            blocks,
        }])
    }

    fn figure(&mut self, value: &Value) -> Result<Vec<Block>, Error> {
        let [attr, caption, body] = parts(value)?;
        let id = attr_id(attr)?;
        let label = self.labels.reference(id)?;
        if label.kind != "figure" {
            return Err(unsupported("figure label has wrong kind"));
        }
        let number = label.number.clone();
        let (caption, description) = self.figure_caption(caption)?;
        let figure_body = self.blocks(array(body)?)?;
        let (source, alt) = figure_image(&figure_body)?;
        let alt = plain_text(alt);
        let output = figure_blocks(source, alt, description, &number, caption);
        Ok(vec![Block::Component {
            id: ComponentId(id.into()),
            name: "paper-figure".into(),
            properties: BTreeMap::new(),
            blocks: output,
        }])
    }

    fn figure_caption(&mut self, caption: &Value) -> Result<(Vec<Block>, String), Error> {
        let [short, caption] = parts(caption)?;
        if !short.is_null() {
            return Err(unsupported("short figure captions"));
        }
        let caption = self.blocks(array(caption)?)?;
        let description = caption
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph { content } => Some(plain_text(content)),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        if description.trim().is_empty() {
            return Err(unsupported("figures require descriptive captions"));
        }
        Ok((caption, description))
    }
}

fn figure_blocks(
    source: &str,
    alt: String,
    description: String,
    number: &str,
    mut caption: Vec<Block>,
) -> Vec<Block> {
    let mut blocks = vec![Block::Figure(berlin_document::Figure {
        source: source.into(),
        alt: Some(if alt.trim().is_empty() {
            description
        } else {
            alt
        }),
        caption: None,
    })];
    if let Some(Block::Paragraph { content }) = caption.first_mut() {
        content.splice(0..0, text(&format!("Figure {number}. ")));
    }
    blocks.extend(caption);
    blocks
}

fn append_citation_suffix(content: &mut Vec<Inline>, suffix: Vec<Inline>) {
    if !suffix.is_empty() {
        content.extend(text(", "));
        content.extend(suffix);
    }
}

fn figure_image(blocks: &[Block]) -> Result<(&str, &[Inline]), Error> {
    let [Block::Paragraph { content }] = blocks else {
        return Err(unsupported("figures currently require one image"));
    };
    let images = content
        .iter()
        .filter(|inline| {
            !matches!(inline, Inline::SoftBreak | Inline::LineBreak)
                && !matches!(inline, Inline::Text { value } if value.trim().is_empty())
        })
        .collect::<Vec<_>>();
    let [
        Inline::Image {
            source,
            description: alt,
            ..
        },
    ] = images.as_slice()
    else {
        return Err(unsupported(
            "figures currently require one image without additional body prose",
        ));
    };
    Ok((source, alt))
}

fn nonempty_title(title: &str) -> Option<String> {
    (!title.is_empty()).then(|| title.into())
}

fn link(destination: &str, title: &Value, content: Vec<Inline>) -> Result<Inline, Error> {
    if let Some(target) = destination.strip_prefix('#') {
        return Ok(Inline::CrossReference {
            target: ComponentId(target.into()),
            content,
        });
    }
    if !["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| destination.starts_with(scheme))
    {
        return Err(unsupported(
            "only web/mail links and local references are supported",
        ));
    }
    Ok(Inline::Link {
        destination: destination.into(),
        title: nonempty_title(string(title)?),
        content,
    })
}

fn image_attributes(attr: &Value) -> Result<(), Error> {
    let [id, classes, attributes] = parts(attr)?;
    if !string(id)?.is_empty() || !array(classes)?.is_empty() {
        return Err(unsupported("inline image identity/classes"));
    }
    array(attributes)?.iter().try_for_each(image_dimension)
}

fn image_dimension(attribute: &Value) -> Result<(), Error> {
    let [key, _] = parts(attribute)?;
    if ["width", "height"].contains(&string(key)?) {
        Ok(())
    } else {
        Err(unsupported("unsupported image attribute"))
    }
}

fn image_target(target: &Value) -> Result<(&str, &str), Error> {
    let [source, title] = parts(target)?;
    let source = string(source)?;
    if !source.starts_with('/') || source.starts_with("//") || source.contains("..") {
        return Err(unsupported(
            "image must be a prepared public paper resource",
        ));
    }
    Ok((source, string(title)?))
}

fn flush_paragraph(content: &mut Vec<Inline>, blocks: &mut Vec<Block>) {
    if !plain_text(content).trim().is_empty()
        || content
            .iter()
            .any(|inline| matches!(inline, Inline::Image { .. }))
    {
        blocks.push(Block::Paragraph {
            content: std::mem::take(content),
        });
    }
    content.clear();
}

fn nest_sections(blocks: Vec<Block>) -> Vec<Block> {
    fn consume(
        input: &mut std::iter::Peekable<std::vec::IntoIter<Block>>,
        parent: u8,
    ) -> Vec<Block> {
        let mut output = Vec::new();
        while let Some(block) = input.peek() {
            if matches!(block, Block::Heading { level, .. } if *level <= parent) {
                break;
            }
            match input.next().expect("peeked block") {
                Block::Heading {
                    level,
                    id: Some(id),
                    content,
                } => output.push(Block::Section {
                    id: ComponentId(id),
                    level,
                    role: None,
                    title: content,
                    blocks: consume(input, level),
                }),
                block => output.push(block),
            }
        }
        output
    }
    consume(&mut blocks.into_iter().peekable(), 0)
}

fn tag(value: &Value) -> Result<&str, Error> {
    string(&value["t"])
}
fn string(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .ok_or_else(|| unsupported("expected a Pandoc string"))
}
fn array(value: &Value) -> Result<&[Value], Error> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| unsupported("expected a Pandoc array"))
}
fn parts<const N: usize>(value: &Value) -> Result<&[Value; N], Error> {
    array(value)?
        .try_into()
        .map_err(|_| unsupported(format!("expected {N} Pandoc fields")))
}
fn text(value: &str) -> Vec<Inline> {
    vec![Inline::Text {
        value: value.into(),
    }]
}
fn empty_attr(value: &Value) -> Result<(), Error> {
    if !attr_id(value)?.is_empty() {
        return Err(unsupported("inline IDs are not supported"));
    }
    Ok(())
}
fn attr_id(value: &Value) -> Result<&str, Error> {
    let [id, classes, attrs] = parts(value)?;
    if let Some(class) = array(classes)?.first() {
        string(class)?;
        return Err(unsupported(format!("unsupported class '{class}'")));
    }
    array(attrs)?.iter().try_for_each(permitted_attribute)?;
    string(id)
}

fn permitted_attribute(attr: &Value) -> Result<(), Error> {
    let [key, value] = parts(attr)?;
    if string(key)? != "entry-spacing" || string(value)? != "0" {
        return Err(unsupported(format!("unsupported attribute '{attr}'")));
    }
    Ok(())
}
