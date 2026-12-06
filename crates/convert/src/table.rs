//! Tables, which the block model has no node for: written as a raw Typst
//! `#table(..)`, each cell's blocks serialized by the doc model.

use mycel_doc_model::{Node, kind, to_typst};

/// One table cell: its blocks and how many columns it spans.
#[derive(Debug, Default)]
pub(crate) struct Cell {
    pub(crate) blocks: Vec<Node>,
    pub(crate) colspan: usize,
}

/// A `rawTypst` block holding `#table(..)` for `rows`. The first
/// `header_rows` rows go in `table.header(..)`. `None` for a table with no
/// cells.
pub(crate) fn table(rows: &[Vec<Cell>], header_rows: usize) -> Option<Node> {
    let columns = rows.iter().map(|row| row.iter().map(|c| c.colspan.max(1)).sum::<usize>()).max()?;
    if columns == 0 {
        return None;
    }
    let mut out = format!("#table(\n  columns: {columns},\n");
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
    Some(Node::new(kind::RAW_TYPST).attr("source", out))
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
        let node = table(&rows, 1).unwrap();
        assert_eq!(
            node.attrs["source"],
            "#table(\n  columns: 2,\n  table.header([A], [B]),\n  [1], [2],\n)"
        );
    }

    #[test]
    fn table_should_pad_short_rows_with_empty_cells() {
        let rows = vec![vec![cell("a"), cell("b")], vec![cell("c")]];
        let node = table(&rows, 0).unwrap();
        assert_eq!(node.attrs["source"], "#table(\n  columns: 2,\n  [a], [b],\n  [c], [],\n)");
    }

    #[test]
    fn table_should_escape_markup_in_cells() {
        let rows = vec![vec![cell("#x *y*")]];
        let node = table(&rows, 0).unwrap();
        assert_eq!(node.attrs["source"], "#table(\n  columns: 1,\n  [\\#x \\*y\\*],\n)");
    }
}
