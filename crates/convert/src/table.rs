//! Tables: a `table` block when the block model can hold them, else a raw
//! Typst `#table(..)`; each cell's blocks serialized by the doc model.

use std::fmt::Write as _;

use mycel_doc_model::{Node, from_typst, kind, to_typst};

/// One table cell: its blocks and how many columns it spans.
#[derive(Debug, Default)]
pub(crate) struct Cell {
    pub(crate) blocks: Vec<Node>,
    pub(crate) colspan: usize,
}

/// A `table` block (or a `rawTypst` `#table(..)`) for `rows`. The first
/// `header_rows` rows go in `table.header(..)`. `widths` are the columns'
/// widths as Typst, used when there is one per column; `args` are other
/// named arguments (`inset`, `align`). `None` for a table with no cells.
pub(crate) fn table(rows: &[Vec<Cell>], header_rows: usize, widths: &[String], args: &[(&str, String)]) -> Option<Node> {
    let columns = rows.iter().map(|row| row.iter().map(|c| c.colspan.max(1)).sum::<usize>()).max()?;
    if columns == 0 {
        return None;
    }
    // A one-track array needs its comma: `(2cm,)`.
    let tracks = match widths {
        [width] if columns == 1 => format!("({width},)"),
        _ if widths.len() == columns => format!("({})", widths.join(", ")),
        _ => columns.to_string(),
    };
    let mut out = format!("#table(\n  columns: {tracks},\n");
    for (name, value) in args {
        let _ = writeln!(out, "  {name}: {value},");
    }
    let header_rows = header_rows.min(rows.len().saturating_sub(1));
    if header_rows > 0 {
        let cells: Vec<String> = rows[..header_rows].iter().flat_map(|row| row_cells(row, columns)).collect();
        out.push_str("  table.header(");
        out.push_str(&cells.join(", "));
        out.push_str("),\n");
    }
    for row in &rows[header_rows..] {
        out.push_str("  ");
        out.push_str(&row_cells(row, columns).join(", "));
        out.push_str(",\n");
    }
    out.push(')');
    // The editor's table block when it can hold the table (cells of plain
    // paragraphs), else the call as raw Typst.
    let block = from_typst(&out).content.into_iter().next().filter(|node| node.kind == kind::TABLE);
    Some(block.unwrap_or_else(|| Node::new(kind::RAW_TYPST).attr("source", out)))
}

/// The `#table(..)` source of a block made by [`table`], or `None` when
/// `node` isn't one.
pub(crate) fn table_source(node: &Node) -> Option<String> {
    match node.kind.as_str() {
        kind::TABLE => Some(markup(std::slice::from_ref(node))),
        kind::RAW_TYPST => node.str_attr("source").filter(|s| s.starts_with("#table(")).map(str::to_string),
        _ => None,
    }
}

/// The row's cells as Typst, padded with empty cells to `columns`.
fn row_cells(row: &[Cell], columns: usize) -> Vec<String> {
    let mut used = 0;
    let mut out = Vec::with_capacity(columns);
    for cell in row {
        let span = cell.colspan.max(1);
        let body = markup(&cell.blocks);
        out.push(if span > 1 { format!("table.cell(colspan: {span})[{body}]") } else { format!("[{body}]") });
        used += span;
    }
    out.extend((used..columns).map(|_| "[]".to_string()));
    out
}

/// Blocks as Typst markup, for inside `[..]` (a cell, a caption).
pub(crate) fn markup(blocks: &[Node]) -> String {
    let doc = Node::new(kind::DOC).with(blocks.to_vec());
    // The serializer only fails on a non-`doc` root, which this isn't.
    let source = to_typst(&doc).map_or_default(|s| s.source);
    source.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn cell(text: &str) -> Cell {
        Cell { blocks: vec![Node::new(kind::PARAGRAPH).with(vec![Node::text(text, vec![])])], colspan: 1 }
    }

    #[test]
    fn table_should_put_the_first_row_in_the_header_when_asked() {
        let rows = vec![vec![cell("A"), cell("B")], vec![cell("1"), cell("2")]];
        let node = table(&rows, 1, &[], &[]).unwrap();
        assert_eq!(
            table_source(&node).unwrap(),
            "#table(\n  columns: 2,\n  table.header([A], [B]),\n  [1], [2],\n)"
        );
    }

    #[test]
    fn table_should_pad_short_rows_with_empty_cells() {
        let rows = vec![vec![cell("a"), cell("b")], vec![cell("c")]];
        let node = table(&rows, 0, &[], &[]).unwrap();
        assert_eq!(table_source(&node).unwrap(), "#table(\n  columns: 2,\n  [a], [b],\n  [c], [],\n)");
    }

    #[test]
    fn table_should_escape_markup_in_cells() {
        let rows = vec![vec![cell("#x *y*")]];
        let node = table(&rows, 0, &[], &[]).unwrap();
        assert_eq!(table_source(&node).unwrap(), "#table(\n  columns: 1,\n  [\\#x \\*y\\*],\n)");
    }

    #[test]
    fn table_should_be_a_table_block_when_its_cells_are_paragraphs() {
        let node = table(&[vec![cell("a"), cell("b")]], 0, &[], &[]).unwrap();
        assert_eq!(node.kind, kind::TABLE);
    }

    #[test]
    fn table_should_stay_raw_typst_when_a_cell_holds_a_list() {
        let item = Node::new(kind::LIST_ITEM).with(vec![Node::new(kind::PARAGRAPH).with(vec![Node::text("x", vec![])])]);
        let list = Cell { blocks: vec![Node::new(kind::BULLET_LIST).with(vec![item])], colspan: 1 };
        let node = table(&[vec![list, cell("b")]], 0, &[], &[]).unwrap();
        assert_eq!(node.kind, kind::RAW_TYPST);
    }
}
