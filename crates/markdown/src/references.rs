//! Explicit equation labels and bibliography entries shared by both projections.
use crate::{Error, front_matter::FrontMatter};
use berlin_document::{Block, ComponentId, Document, Equation, Inline};
use comrak::nodes::{AstNode, NodeValue};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reference {
    pub id: String,
    pub text: String,
    pub url: Option<String>,
    pub label: Option<String>,
}

pub(super) struct References {
    equations: BTreeMap<String, String>,
    bibliography: Vec<Reference>,
    cited: Vec<String>,
}

pub(super) fn expression(tex: &str) -> Result<(Option<String>, String), String> {
    let mut labels = commands(tex)?
        .into_iter()
        .filter(|command| command.kind == CommandKind::Label);
    let Some(label) = labels.next() else {
        return Ok((None, tex.into()));
    };
    if labels.next().is_some() {
        return Err("an equation must have at most one label".into());
    }
    let mut source = tex.to_owned();
    source.replace_range(label.span, "");
    if let Some(body) = equation_body(&source) {
        source = body.to_owned();
    }
    Ok((Some(label.arguments.into()), source))
}

fn equation_body(source: &str) -> Option<&str> {
    let trimmed = source.trim();
    ["equation", "equation*"]
        .into_iter()
        .find_map(|environment| {
            trimmed
                .strip_prefix(&format!("\\begin{{{environment}}}"))
                .and_then(|body| body.strip_suffix(&format!("\\end{{{environment}}}")))
                .map(str::trim)
        })
}

impl References {
    pub fn collect<'a>(
        root: &'a AstNode<'a>,
        matter: Option<&FrontMatter>,
        uri: &str,
    ) -> Result<Self, Error> {
        let mut result = Self {
            equations: BTreeMap::new(),
            bibliography: matter.map(|m| m.references.clone()).unwrap_or_default(),
            cited: Vec::new(),
        };
        validate_bibliography(&result.bibliography, uri)?;
        for node in root.descendants() {
            result.observe_node(node, uri)?;
        }
        Ok(result)
    }

    fn observe_node<'a>(&mut self, node: &'a AstNode<'a>, uri: &str) -> Result<(), Error> {
        let data = node.data.borrow();
        let value = &data.value;
        if let Some((tex, berlin_math::DisplayMode::Block)) = crate::math::expression(value) {
            self.add_equation(tex)
                .map_err(|message| invalid(uri, message))?;
        }
        if let NodeValue::Text(text) = value {
            self.add_citations(node, text)
                .map_err(|message| invalid(uri, message))?;
        }
        Ok(())
    }

    fn add_equation(&mut self, tex: &str) -> Result<(), String> {
        if let Some(id) = expression(tex)?.0 {
            let number = (self.equations.len() + 1).to_string();
            if self.equations.insert(id, number).is_some() {
                return Err("duplicate equation label".into());
            }
        }
        Ok(())
    }

    fn add_citations<'a>(&mut self, node: &'a AstNode<'a>, text: &str) -> Result<(), String> {
        let commands = commands(text)?;
        if !commands.is_empty() && inside_reference_label(node) {
            return Err("equation references and citations belong in prose, not headings, links or image descriptions".into());
        }
        for command in commands
            .iter()
            .filter(|command| command.kind == CommandKind::Cite)
        {
            for id in citation_ids(command.arguments) {
                self.cite(id)?;
            }
        }
        Ok(())
    }

    fn cite(&mut self, id: &str) -> Result<(), String> {
        if !self.bibliography.iter().any(|entry| entry.id == id) {
            return Err(format!("unknown citation '{id}'"));
        }
        if !self.cited.iter().any(|seen| seen == id) {
            self.cited.push(id.into());
        }
        Ok(())
    }

    pub fn number(&self, id: &str) -> Result<&str, String> {
        self.equations
            .get(id)
            .map(String::as_str)
            .ok_or_else(|| format!("unknown equation reference '{id}'"))
    }

    fn inlines(&self, value: &str, commands: &[Command<'_>]) -> Result<Vec<Inline>, String> {
        let mut output = Vec::new();
        let mut offset = 0;
        for command in commands {
            output.push(Inline::Text {
                value: value[offset..command.span.start].into(),
            });
            match command.kind {
                CommandKind::Label => return Err("labels must be inside display equations".into()),
                CommandKind::Cite => self.citation_inlines(command.arguments, &mut output)?,
                CommandKind::Ref | CommandKind::EquationRef => {
                    let number = self.number(command.arguments)?;
                    let label = if command.kind == CommandKind::EquationRef {
                        format!("({number})")
                    } else {
                        number.into()
                    };
                    output.push(Inline::CrossReference {
                        target: ComponentId(command.arguments.into()),
                        content: vec![Inline::Text { value: label }],
                    });
                }
            }
            offset = command.span.end;
        }
        output.push(Inline::Text {
            value: value[offset..].into(),
        });
        Ok(output)
    }

    fn citation_inlines(&self, arguments: &str, output: &mut Vec<Inline>) -> Result<(), String> {
        output.push(Inline::Text { value: "[".into() });
        for (index, id) in citation_ids(arguments).enumerate() {
            if index != 0 {
                output.push(Inline::Text { value: ", ".into() });
            }
            output.push(Inline::CrossReference {
                target: ComponentId(format!("ref-{id}")),
                content: vec![Inline::Text {
                    value: self.citation_label(id)?,
                }],
            });
        }
        output.push(Inline::Text { value: "]".into() });
        Ok(())
    }

    fn citation_label(&self, id: &str) -> Result<String, String> {
        let index = self
            .cited
            .iter()
            .position(|key| key == id)
            .ok_or_else(|| format!("unknown citation '{id}'"))?;
        let entry = self
            .bibliography
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("missing bibliography entry '{id}'"))?;
        Ok(entry
            .label
            .clone()
            .unwrap_or_else(|| (index + 1).to_string()))
    }

    pub fn resolve(&self, document: &mut Document) -> Result<(), String> {
        self.blocks(&mut document.blocks)?;
        if !self.cited.is_empty() {
            document.blocks.push(Block::Section {
                id: ComponentId("references".into()),
                level: 2,
                role: None,
                title: vec![Inline::Text {
                    value: "References".into(),
                }],
                blocks: self.bibliography_blocks()?,
            });
        }
        Ok(())
    }

    fn blocks(&self, blocks: &mut [Block]) -> Result<(), String> {
        for block in blocks {
            self.resolve_equation(block)?;
            // Code captions retain their original reference syntax.
            if !matches!(block, Block::Code(_)) {
                block
                    .inline_passages_mut()
                    .try_for_each(|passage| self.map_inlines(passage))?;
            }
            block
                .child_blocks_mut()
                .try_for_each(|children| self.blocks(children))?;
        }
        Ok(())
    }

    fn resolve_equation(&self, block: &mut Block) -> Result<(), String> {
        if let Block::Math { tex } = block
            && let (Some(id), body) = expression(tex)?
        {
            *block = Block::Equation(Equation {
                number: self.number(&id)?.into(),
                id: ComponentId(id),
                tex: body,
            });
        }
        Ok(())
    }

    fn text_inlines(&self, value: &str) -> Result<Vec<Inline>, String> {
        self.inlines(value, &commands(value)?)
    }

    fn map_inlines(&self, inlines: &mut Vec<Inline>) -> Result<(), String> {
        let mut output = Vec::new();
        for mut inline in std::mem::take(inlines) {
            match &mut inline {
                Inline::Text { value } => {
                    output.extend(self.text_inlines(value)?);
                    continue;
                }
                Inline::Emphasis { content }
                | Inline::Strong { content }
                | Inline::Strikethrough { content }
                | Inline::Link { content, .. }
                | Inline::CrossReference { content, .. } => self.map_inlines(content)?,
                Inline::DocumentLink(link) => self.map_inlines(&mut link.content)?,
                _ => {}
            }
            output.push(inline);
        }
        *inlines = output;
        Ok(())
    }

    fn bibliography_blocks(&self) -> Result<Vec<Block>, String> {
        self.cited
            .iter()
            .map(|id| {
                let entry = self
                    .bibliography
                    .iter()
                    .find(|entry| &entry.id == id)
                    .unwrap();
                let mut content = vec![Inline::Text {
                    value: format!("[{}] {}", self.citation_label(id)?, entry.text),
                }];
                if let Some(url) = &entry.url {
                    content.push(Inline::Text { value: " ".into() });
                    content.push(Inline::Link {
                        destination: url.clone(),
                        title: None,
                        content: vec![Inline::Text {
                            value: "Source".into(),
                        }],
                    });
                }
                Ok(Block::Component {
                    id: ComponentId(format!("ref-{id}")),
                    name: "bibliography-entry".into(),
                    properties: BTreeMap::new(),
                    blocks: vec![Block::Paragraph { content }],
                })
            })
            .collect()
    }

    pub fn render_text(&self, value: &str) -> Result<Option<String>, String> {
        let commands = commands(value)?;
        if commands.is_empty() {
            return Ok(None);
        }
        let mut output = String::new();
        for inline in self.inlines(value, &commands)? {
            match inline {
                Inline::Text { value } => output.push_str(&escape(&value)),
                Inline::CrossReference { target, content } => output.push_str(&format!(
                    "<a href=\"#{}\">{}</a>",
                    escape(&target.0),
                    escape(&berlin_document::plain_text(&content))
                )),
                _ => unreachable!(),
            }
        }
        Ok(Some(output))
    }

    pub fn bibliography_html(&self) -> Result<String, String> {
        if self.cited.is_empty() {
            return Ok(String::new());
        }
        let mut html = String::from("<section id=\"references\"><h2>References</h2>\n");
        for id in &self.cited {
            let entry = self
                .bibliography
                .iter()
                .find(|entry| &entry.id == id)
                .unwrap();
            html.push_str(&format!(
                "<p id=\"ref-{}\">[{}] {}",
                escape(id),
                escape(&self.citation_label(id)?),
                escape(&entry.text)
            ));
            if let Some(url) = &entry.url {
                html.push_str(&format!(" <a href=\"{}\">Source</a>", escape(url)));
            }
            html.push_str("</p>\n");
        }
        html.push_str("</section>\n");
        Ok(html)
    }
}

pub(super) fn invalid(uri: &str, message: String) -> Error {
    Error::InvalidDocument {
        source_uri: uri.into(),
        message,
    }
}
pub(super) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn identifier(value: &str) -> Result<(), String> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err("reference IDs use ASCII letters, digits, '.', '_', ':' and '-'".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CommandKind {
    Label,
    Ref,
    EquationRef,
    Cite,
}

impl CommandKind {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "label" => Some(Self::Label),
            "ref" => Some(Self::Ref),
            "eqref" => Some(Self::EquationRef),
            "cite" => Some(Self::Cite),
            _ => None,
        }
    }

    fn validate_arguments(self, arguments: &str) -> Result<(), String> {
        match self {
            Self::Cite => citation_ids(arguments).try_for_each(identifier),
            _ => identifier(arguments),
        }
    }
}

struct Command<'a> {
    span: Range<usize>,
    kind: CommandKind,
    arguments: &'a str,
}

fn commands(value: &str) -> Result<Vec<Command<'_>>, String> {
    let mut output = Vec::new();
    let mut offset = 0;
    while let Some(relative) = value[offset..].find('\\') {
        let start = offset + relative;
        let tail = &value[start + 1..];
        let length = tail.bytes().take_while(u8::is_ascii_alphabetic).count();
        if length == 0 {
            offset = start + 1 + tail.chars().next().map_or(0, char::len_utf8);
            continue;
        }
        let name = &tail[..length];
        offset = start + 1 + length;
        if let Some(kind) = CommandKind::from_name(name) {
            let (arguments, tail) = command_arguments(&value[offset..], name)?;
            kind.validate_arguments(arguments)?;
            offset = value.len() - tail.len();
            output.push(Command {
                span: start..offset,
                kind,
                arguments,
            });
        }
    }
    Ok(output)
}

fn command_arguments<'a>(tail: &'a str, name: &str) -> Result<(&'a str, &'a str), String> {
    let rest = tail
        .trim_start()
        .strip_prefix('{')
        .ok_or_else(|| format!("\\{name} needs a braced identifier"))?;
    rest.split_once('}')
        .ok_or_else(|| format!("unclosed \\{name}"))
}

fn citation_ids(arguments: &str) -> impl Iterator<Item = &str> {
    arguments.split(',').map(str::trim)
}

fn inside_reference_label<'a>(node: &'a AstNode<'a>) -> bool {
    node.ancestors().skip(1).any(|ancestor| {
        matches!(
            ancestor.data.borrow().value,
            NodeValue::Link(_) | NodeValue::Image(_) | NodeValue::Heading(_)
        )
    })
}

fn validate_bibliography(bibliography: &[Reference], uri: &str) -> Result<(), Error> {
    let mut ids = HashSet::new();
    for entry in bibliography {
        identifier(&entry.id).map_err(|message| invalid(uri, message))?;
        if !ids.insert(&entry.id)
            || entry.text.trim().is_empty()
            || entry.label.as_ref().is_some_and(|l| l.trim().is_empty())
        {
            return Err(invalid(
                uri,
                "invalid or duplicate bibliography entry".into(),
            ));
        }
        if let Some(url) = &entry.url
            && !url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
        {
            return Err(invalid(
                uri,
                "bibliography URLs must use HTTP or HTTPS".into(),
            ));
        }
    }
    Ok(())
}
