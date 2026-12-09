//! Prepare each distinct equation once before writing any document HTML.
use berlin_document::{Block, Document, Inline};
use berlin_math::{DisplayMode, Error, MathMl};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct MathRenderings {
    inline: HashMap<String, MathMl>,
    display: HashMap<String, MathMl>,
}

impl MathRenderings {
    pub fn for_document(document: &Document) -> Result<Self, Error> {
        Self::for_blocks(&document.blocks)
    }

    pub fn for_blocks(blocks: &[Block]) -> Result<Self, Error> {
        let mut rendered = Self::default();
        rendered.blocks(blocks)?;
        Ok(rendered)
    }

    pub fn is_empty(&self) -> bool {
        self.inline.is_empty() && self.display.is_empty()
    }

    pub fn get(&self, tex: &str, display: bool) -> &str {
        let map = if display { &self.display } else { &self.inline };
        map.get(tex)
            .expect("document equations were prepared before HTML rendering")
            .as_str()
    }

    fn insert(&mut self, tex: &str, display: bool) -> Result<(), Error> {
        let map = if display {
            &mut self.display
        } else {
            &mut self.inline
        };
        if !map.contains_key(tex) {
            let mode = if display {
                DisplayMode::Block
            } else {
                DisplayMode::Inline
            };
            map.insert(tex.to_owned(), berlin_math::render(tex, mode)?);
        }
        Ok(())
    }

    fn blocks(&mut self, blocks: &[Block]) -> Result<(), Error> {
        for block in blocks {
            self.block(block)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block) -> Result<(), Error> {
        match block {
            Block::Math { tex } => return self.insert(tex, true),
            Block::Equation(equation) => return self.insert(&equation.tex, true),
            _ => {}
        }
        for passage in block.inline_passages() {
            self.inlines(passage)?;
        }
        for children in block.child_blocks() {
            self.blocks(children)?;
        }
        Ok(())
    }

    fn inlines(&mut self, inlines: &[Inline]) -> Result<(), Error> {
        for inline in inlines {
            if let Inline::Math { tex } = inline {
                self.insert(tex, false)?;
            }
            if let Some(content) = inline.child_inlines() {
                self.inlines(content)?;
            }
        }
        Ok(())
    }
}
