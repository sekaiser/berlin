//! Additive, fallible semantic text seam for portable fragments. Legacy drafts
//! continue using their existing projection and byte fixtures unchanged.
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};

use berlin_document::{
    Block, CodeBlock, DocumentLink, Figure, Inline, List, ListItem, PropertyValue, Table,
};

#[derive(Default)]
pub struct Context {
    pub destinations: HashMap<String, String>,
    pub document_urls: HashMap<String, String>,
}
impl Context {
    fn url<'a>(&'a self, original: &'a str) -> &'a str {
        self.destinations
            .get(original)
            .map_or(original, String::as_str)
    }
}

pub fn write_blocks(
    blocks: &[Block],
    context: &Context,
    output: &mut impl Write,
) -> io::Result<()> {
    FragmentWriter { context, output }.blocks(blocks)
}

struct FragmentWriter<'a, W> {
    context: &'a Context,
    output: &'a mut W,
}

impl<W: Write> FragmentWriter<'_, W> {
    fn separated<T>(
        &mut self,
        items: &[T],
        separator: &[u8],
        mut write_item: impl FnMut(&mut Self, usize, &T) -> io::Result<()>,
    ) -> io::Result<()> {
        for (index, item) in items.iter().enumerate() {
            if index != 0 {
                self.output.write_all(separator)?;
            }
            write_item(self, index, item)?;
        }
        Ok(())
    }

    fn blocks(&mut self, blocks: &[Block]) -> io::Result<()> {
        self.separated(blocks, b"\n\n", |writer, _, block| writer.block(block))
    }

    fn block(&mut self, block: &Block) -> io::Result<()> {
        match block {
            Block::Section { title, blocks, .. } => self.section(title, blocks),
            Block::BlockQuote { blocks } => self.prefixed_blocks(b"> ", blocks),
            Block::Component {
                name,
                properties,
                blocks,
                ..
            } => self.component(name, properties, blocks),
            Block::List(list) => self.list(list),
            Block::Table(table) => self.table(table),
            Block::FootnoteDefinition { name, blocks } => {
                self.prefixed_blocks(format!("[{name}] ").as_bytes(), blocks)
            }
            Block::Paragraph { .. }
            | Block::Heading { .. }
            | Block::Code(_)
            | Block::Figure(_)
            | Block::Math { .. }
            | Block::Equation(_)
            | Block::ThematicBreak
            | Block::Html { .. } => self.leaf_block(block),
        }
    }

    fn leaf_block(&mut self, block: &Block) -> io::Result<()> {
        match block {
            Block::Paragraph { content } | Block::Heading { content, .. } => self.inlines(content),
            Block::Code(code) => self.code(code),
            Block::Figure(figure) => self.figure(figure),
            Block::Math { tex } => write!(self.output, "\\[{tex}\\]"),
            Block::Equation(equation) => {
                write!(self.output, "\\[{}\\] ({})", equation.tex, equation.number)
            }
            Block::ThematicBreak => self.output.write_all(b"---"),
            Block::Html { .. } => Err(io::Error::other(
                "UnsupportedChannelFeature: raw HTML is not portable text",
            )),
            _ => unreachable!("container blocks are handled before their leaves"),
        }
    }

    fn section(&mut self, title: &[Inline], blocks: &[Block]) -> io::Result<()> {
        self.inlines(title)?;
        self.prefixed_blocks(b"\n\n", blocks)
    }

    fn prefixed_blocks(&mut self, prefix: &[u8], blocks: &[Block]) -> io::Result<()> {
        self.output.write_all(prefix)?;
        self.blocks(blocks)
    }

    fn component(
        &mut self,
        name: &str,
        properties: &BTreeMap<String, PropertyValue>,
        blocks: &[Block],
    ) -> io::Result<()> {
        match name {
            "bibliography-entry" => {
                if !properties.is_empty() || blocks.is_empty() {
                    return Err(io::Error::other(
                        "InvalidProperty: invalid bibliography entry",
                    ));
                }
                self.blocks(blocks)
            }
            "berlin.callout@1" => self.callout(properties, blocks),
            _ => Err(io::Error::other(format!(
                "UnsupportedChannelComponent: {name}"
            ))),
        }
    }

    fn callout(
        &mut self,
        properties: &BTreeMap<String, PropertyValue>,
        blocks: &[Block],
    ) -> io::Result<()> {
        let kind = callout_kind(properties)?;
        write!(self.output, "[{kind}]")?;
        if let Some(PropertyValue::Text(title)) = properties.get("title") {
            write!(self.output, " {title}")?;
        }
        self.prefixed_blocks(b"\n", blocks)
    }

    fn code(&mut self, code: &CodeBlock) -> io::Result<()> {
        if let Some(caption) = &code.caption {
            self.inlines(caption)?;
            self.output.write_all(b"\n\n")?;
        }
        self.output.write_all(code.value.as_bytes())
    }

    fn figure(&mut self, figure: &Figure) -> io::Result<()> {
        if let Some(caption) = &figure.caption {
            writeln!(self.output, "{caption}")?;
        }
        self.output
            .write_all(self.context.url(&figure.source).as_bytes())
    }

    fn list(&mut self, list: &List) -> io::Result<()> {
        self.separated(&list.items, b"\n", |writer, index, item| {
            writer.list_item(list, index, item)
        })
    }

    fn list_item(&mut self, list: &List, index: usize, item: &ListItem) -> io::Result<()> {
        if list.ordered {
            write!(self.output, "{}. ", list.start.unwrap_or(1) + index)?;
        } else {
            self.output.write_all(b"- ")?;
        }
        if let Some(checked) = item.checked {
            let mark = if checked { 'x' } else { ' ' };
            write!(self.output, "[{mark}] ")?;
        }
        self.blocks(&item.blocks)
    }

    fn table(&mut self, table: &Table) -> io::Result<()> {
        self.separated(&table.rows, b"\n", |writer, _, row| {
            writer.separated(&row.cells, b" | ", |writer, _, cell| writer.inlines(cell))
        })
    }

    fn inlines(&mut self, inlines: &[Inline]) -> io::Result<()> {
        inlines.iter().try_for_each(|inline| self.inline(inline))
    }

    fn inline(&mut self, inline: &Inline) -> io::Result<()> {
        match inline {
            Inline::Emphasis { content }
            | Inline::Strong { content }
            | Inline::Strikethrough { content } => self.inlines(content),
            Inline::Link {
                destination,
                content,
                ..
            } => self.link(content, destination),
            Inline::CrossReference { target, content } => {
                self.link(content, &format!("#{}", target.0))
            }
            Inline::DocumentLink(link) => self.document_link(link),
            Inline::Git(link) => self.inlines(&link.content),
            Inline::Image {
                source,
                description,
                ..
            } => self.link(description, source),
            Inline::Text { .. }
            | Inline::Code { .. }
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::FootnoteReference { .. }
            | Inline::Math { .. }
            | Inline::Html { .. } => self.literal(inline),
        }
    }

    fn link(&mut self, label: &[Inline], destination: &str) -> io::Result<()> {
        self.inlines(label)?;
        write!(self.output, " ({})", self.context.url(destination))
    }

    fn document_link(&mut self, link: &DocumentLink) -> io::Result<()> {
        self.inlines(&link.content)?;
        let url = self
            .context
            .document_urls
            .get(&link.target.0)
            .ok_or_else(|| {
                io::Error::other("UnresolvedReference: missing original document URL")
            })?;
        write!(self.output, " ({url}")?;
        if let Some(fragment) = &link.fragment {
            write!(self.output, "#{fragment}")?;
        }
        self.output.write_all(b")")
    }

    fn literal(&mut self, inline: &Inline) -> io::Result<()> {
        match inline {
            Inline::Text { value } | Inline::Code { value } => {
                self.output.write_all(value.as_bytes())
            }
            Inline::SoftBreak | Inline::LineBreak => self.output.write_all(b"\n"),
            Inline::FootnoteReference { name } => write!(self.output, "[{name}]"),
            Inline::Math { tex } => write!(self.output, "\\({tex}\\)"),
            Inline::Html { .. } => Err(io::Error::other(
                "UnsupportedChannelFeature: raw inline HTML is not portable text",
            )),
            _ => unreachable!("structured inlines are handled before literal output"),
        }
    }
}

fn callout_kind(properties: &BTreeMap<String, PropertyValue>) -> io::Result<&str> {
    let Some(PropertyValue::Text(kind)) = properties.get("kind") else {
        return Err(io::Error::other(
            "InvalidProperty: callout kind is required",
        ));
    };
    if ["note", "warning", "tip"].contains(&kind.as_str()) {
        Ok(kind)
    } else {
        Err(io::Error::other("InvalidProperty: unknown callout kind"))
    }
}
