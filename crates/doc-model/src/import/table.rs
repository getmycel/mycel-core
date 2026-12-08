//! `#table(..)` → a `table` block, when the block can hold the call exactly.
//!
//! The block holds a grid of cells, each one or more paragraphs. A call is
//! taken only when serializing the block gives back the same table:
//! - `columns:` is a count (`3`) or a literal array (`(1fr, auto)`);
//! - every cell is a content block (`[..]`) or
//!   `table.cell(colspan: n, rowspan: m)[..]`, holding only paragraphs;
//! - the cells fill whole rows (no gaps for Typst's auto-placement to leave);
//! - an optional `table.header(..)` comes first and has only cells;
//! - nothing else: no comments, spreads, `table.hline()`, cell positions or
//!   trailing `[..]` cells.
//!
//! Other named arguments (`stroke`, `inset`, `align`, ..) are kept verbatim.
//! Anything else stays a function block, edited as source.

use serde_json::Value;
use typst_syntax::SyntaxKind;
use typst_syntax::ast::{self, AstNode};

use super::{body_blocks, src};
use crate::model::{FnArg, Node, kind};

/// The most columns a table block takes; wider grids are left as source.
const MAX_COLUMNS: usize = 64;

/// A `table` block for the arguments of a `table(..)` call, or `None` when
/// the block can't hold them exactly.
pub(super) fn table(args: ast::Args<'_>) -> Option<Node> {
    if !plain_parens(args) {
        return None;
    }
    let mut columns: Option<(Value, usize)> = None;
    let mut named = Vec::new();
    let mut header: Option<Vec<(Span, Node)>> = None;
    let mut cells = Vec::new();
    for item in args.items() {
        match item {
            ast::Arg::Named(arg) if arg.name().get() == "columns" => columns = Some(column_tracks(arg.expr())?),
            ast::Arg::Named(arg) => {
                named.push(FnArg::named(arg.name().get().as_str(), src(arg.expr().to_untyped())));
            }
            ast::Arg::Pos(ast::Expr::FuncCall(call)) if callee_is(call, "table.header") => {
                // The header must come before every cell.
                if header.is_some() || !cells.is_empty() {
                    return None;
                }
                header = Some(header_cells(call)?);
            }
            ast::Arg::Pos(expr) => cells.push(cell(expr, kind::TABLE_CELL)?),
            ast::Arg::Spread(_) => return None,
        }
    }
    let (columns, count) = columns?;
    let mut grid = match header {
        Some(found) => rows(found, count)?,
        None => Vec::new(),
    };
    grid.extend(rows(cells, count)?);
    if grid.is_empty() {
        return None;
    }
    let mut node = Node::new(kind::TABLE).attr("columns", columns);
    if !named.is_empty() {
        node = node.attr("args", serde_json::to_value(named).ok()?);
    }
    Some(node.with(grid))
}

/// Whether the arguments are one `(..)` group with no comments in it and no
/// content blocks after it (`table(..)[a][b]` adds cells the block would
/// have to move inside).
fn plain_parens(args: ast::Args<'_>) -> bool {
    let mut parens = 0;
    let mut closed = false;
    for child in args.to_untyped().children() {
        match child.kind() {
            SyntaxKind::LeftParen => parens += 1,
            SyntaxKind::RightParen => closed = true,
            SyntaxKind::LineComment | SyntaxKind::BlockComment => return false,
            SyntaxKind::ContentBlock if closed => return false,
            _ => {}
        }
    }
    parens == 1
}

/// `columns:` as the block's attribute and the column count: a count stays a
/// number, a literal array becomes its tracks' source.
fn column_tracks(expr: ast::Expr<'_>) -> Option<(Value, usize)> {
    match expr {
        ast::Expr::Int(int) => {
            let count = usize::try_from(int.get()).ok().filter(|n| (1..=MAX_COLUMNS).contains(n))?;
            Some((Value::from(count), count))
        }
        ast::Expr::Array(array) => {
            let tracks = array
                .items()
                .map(|item| match item {
                    ast::ArrayItem::Pos(track) => Some(Value::from(src(track.to_untyped()))),
                    ast::ArrayItem::Spread(_) => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let count = tracks.len();
            (1..=MAX_COLUMNS).contains(&count).then_some((Value::Array(tracks), count))
        }
        _ => None,
    }
}

/// Whether `call` calls `name` (written as is, e.g. `table.header`).
fn callee_is(call: ast::FuncCall<'_>, name: &str) -> bool {
    src(call.callee().to_untyped()) == name
}

/// The cells of `table.header(..)` or `table.header[..][..]`, or `None` when
/// the block can't hold them (named arguments such as `repeat:`, comments,
/// other content).
fn header_cells(call: ast::FuncCall<'_>) -> Option<Vec<(Span, Node)>> {
    let has_comments = call
        .args()
        .to_untyped()
        .children()
        .any(|c| matches!(c.kind(), SyntaxKind::LineComment | SyntaxKind::BlockComment));
    if has_comments {
        return None;
    }
    call.args()
        .items()
        .map(|item| match item {
            ast::Arg::Pos(expr) => cell(expr, kind::TABLE_HEADER),
            ast::Arg::Named(_) | ast::Arg::Spread(_) => None,
        })
        .collect()
}

/// How many columns and rows a cell takes.
#[derive(Clone, Copy)]
struct Span {
    columns: usize,
    rows: usize,
}

/// One cell and its span: `[..]` or `table.cell(colspan: n, rowspan: m)[..]`.
fn cell(expr: ast::Expr<'_>, cell_kind: &str) -> Option<(Span, Node)> {
    let mut span = Span { columns: 1, rows: 1 };
    let body = match expr {
        ast::Expr::ContentBlock(body) => body,
        ast::Expr::FuncCall(call) if callee_is(call, "table.cell") => {
            let mut body = None;
            for item in call.args().items() {
                match item {
                    ast::Arg::Named(arg) if arg.name().get() == "colspan" => span.columns = count(arg.expr())?,
                    ast::Arg::Named(arg) if arg.name().get() == "rowspan" => span.rows = count(arg.expr())?,
                    ast::Arg::Pos(ast::Expr::ContentBlock(block)) if body.is_none() => body = Some(block),
                    _ => return None,
                }
            }
            body?
        }
        _ => return None,
    };
    Some((span, cell_node(cell_kind, span, body)?))
}

/// An integer literal from 1 to [`MAX_COLUMNS`].
fn count(expr: ast::Expr<'_>) -> Option<usize> {
    let ast::Expr::Int(int) = expr else { return None };
    usize::try_from(int.get()).ok().filter(|n| (1..=MAX_COLUMNS).contains(n))
}

/// A cell node holding the paragraphs of `body` (an empty one if it has none).
fn cell_node(cell_kind: &str, span: Span, body: ast::ContentBlock<'_>) -> Option<Node> {
    let mut paragraphs = body_blocks(body);
    let plain = paragraphs.iter().all(|block| block.kind == kind::PARAGRAPH && block.attrs.is_empty());
    if !plain {
        return None;
    }
    if paragraphs.is_empty() {
        paragraphs.push(Node::new(kind::PARAGRAPH));
    }
    let mut node = Node::new(cell_kind).with(paragraphs);
    if span.columns > 1 {
        node = node.attr("colspan", span.columns);
    }
    if span.rows > 1 {
        node = node.attr("rowspan", span.rows);
    }
    Some(node)
}

/// Cells in rows of `columns`, placed as Typst places them: each in the next
/// column that no cell (or rowspan from above) took. `None` when Typst would
/// leave a gap: a cell that doesn't fit where it lands, a last row that isn't
/// full, a rowspan running past the end, or a row a rowspan fills entirely.
fn rows(cells: Vec<(Span, Node)>, columns: usize) -> Option<Vec<Node>> {
    let mut grid = Vec::new();
    // Per column: for how many rows, from the current one, a cell above
    // still covers it.
    let mut above = vec![0_usize; columns];
    let mut taken = vec![false; columns];
    let mut row = Vec::new();
    for (span, cell) in cells {
        if row.is_empty() {
            for (t, n) in taken.iter_mut().zip(&above) {
                *t = *n > 0;
            }
        }
        let start = taken.iter().position(|t| !t)?;
        let end = start + span.columns;
        if end > columns || taken[start..end].iter().any(|t| *t) {
            return None;
        }
        for c in start..end {
            taken[c] = true;
            above[c] = span.rows;
        }
        row.push(cell);
        if taken.iter().all(|t| *t) {
            grid.push(Node::new(kind::TABLE_ROW).with(std::mem::take(&mut row)));
            for n in &mut above {
                *n = n.saturating_sub(1);
            }
        }
    }
    (row.is_empty() && above.iter().all(|n| *n == 0)).then_some(grid)
}
