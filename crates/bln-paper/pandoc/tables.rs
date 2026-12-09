//! Simple rectangular tables. Spans and nested block cells fail explicitly.
use super::*;
use berlin_document::{Table, TableAlignment, TableRow};

impl Importer<'_> {
    pub(super) fn table(&mut self, value: &Value) -> Result<Vec<Block>, Error> {
        let [attr, caption, columns, head, bodies, foot] = parts(value)?;
        empty_attr(attr)?;
        let alignments = array(columns)?
            .iter()
            .map(column_alignment)
            .collect::<Result<Vec<_>, _>>()?;
        let rows = self.rows_with_header(head, bodies, alignments.len())?;
        validate_footer(foot)?;
        let mut blocks = self.table_caption(caption)?;
        blocks.push(Block::Table(Table { alignments, rows }));
        Ok(blocks)
    }

    fn rows_with_header(
        &mut self,
        head: &Value,
        bodies: &Value,
        columns: usize,
    ) -> Result<Vec<TableRow>, Error> {
        let [head_attr, head_rows] = parts(head)?;
        empty_attr(head_attr)?;
        let mut rows = self.table_rows(array(head_rows)?, true, columns)?;
        for body in array(bodies)? {
            rows.extend(self.body_rows(body, columns)?);
        }
        Ok(rows)
    }

    fn body_rows(&mut self, body: &Value, columns: usize) -> Result<Vec<TableRow>, Error> {
        let [attr, row_headers, intermediate_head, body_rows] = parts(body)?;
        empty_attr(attr)?;
        if row_headers.as_u64() != Some(0) || !array(intermediate_head)?.is_empty() {
            return Err(unsupported("table row headers or intermediate headers"));
        }
        self.table_rows(array(body_rows)?, false, columns)
    }

    fn table_caption(&mut self, caption: &Value) -> Result<Vec<Block>, Error> {
        let [short_caption, caption] = parts(caption)?;
        if !short_caption.is_null() {
            return Err(unsupported("short table captions"));
        }
        self.blocks(array(caption)?)
    }

    fn table_rows(
        &mut self,
        rows: &[Value],
        header: bool,
        columns: usize,
    ) -> Result<Vec<TableRow>, Error> {
        rows.iter()
            .map(|row| {
                let [attr, cells] = parts(row)?;
                empty_attr(attr)?;
                if array(cells)?.len() != columns {
                    return Err(unsupported("non-rectangular table"));
                }
                let cells = array(cells)?
                    .iter()
                    .map(|cell| {
                        let [attr, align, rowspan, colspan, blocks] = parts(cell)?;
                        empty_attr(attr)?;
                        if tag(align)? != "AlignDefault"
                            || rowspan.as_u64() != Some(1)
                            || colspan.as_u64() != Some(1)
                        {
                            return Err(unsupported("table cell spans or alignment overrides"));
                        }
                        let [paragraph] = parts(blocks)?;
                        if !matches!(tag(paragraph)?, "Plain" | "Para") {
                            return Err(unsupported("non-inline table cell"));
                        }
                        self.inlines(array(&paragraph["c"])?)
                    })
                    .collect::<Result<_, Error>>()?;
                Ok(TableRow { header, cells })
            })
            .collect()
    }
}

fn column_alignment(column: &Value) -> Result<TableAlignment, Error> {
    let [align, width] = parts(column)?;
    if tag(width)? != "ColWidthDefault" {
        return Err(unsupported("fixed-width table columns"));
    }
    const ALIGNMENTS: &[(&str, TableAlignment)] = &[
        ("AlignDefault", TableAlignment::None),
        ("AlignLeft", TableAlignment::Left),
        ("AlignRight", TableAlignment::Right),
        ("AlignCenter", TableAlignment::Center),
    ];
    let name = tag(align)?;
    ALIGNMENTS
        .iter()
        .find(|(tag, _)| *tag == name)
        .map(|(_, alignment)| *alignment)
        .ok_or_else(|| unsupported(format!("table alignment '{name}'")))
}

fn validate_footer(foot: &Value) -> Result<(), Error> {
    let [foot_attr, foot_rows] = parts(foot)?;
    empty_attr(foot_attr)?;
    if !array(foot_rows)?.is_empty() {
        return Err(unsupported("table foot rows"));
    }
    Ok(())
}
