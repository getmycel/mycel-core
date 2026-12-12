//! A Word table's look: its column widths, cell margins and alignment as
//! `#table(..)` arguments, and its text size and indent, which go around it.

use std::collections::HashMap;

use super::template::{cm, points, signed_cm};
use crate::xml::Element;

const TWIPS_PER_PT: f64 = 20.0;
/// Word's cell margins when no table style sets any: 0.19cm on either side.
/// An indent below this (1mm, in twips) only nudges the table by about a
/// cell margin, as LibreOffice writes every table: it stays where it is.
const NUDGE: i64 = 57;
const WORD_MARGINS: CellMargins = CellMargins { top: Some(0), bottom: Some(0), left: Some(108), right: Some(108) };

/// A cell's margins in twips, each side where it is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CellMargins {
    top: Option<i64>,
    bottom: Option<i64>,
    left: Option<i64>,
    right: Option<i64>,
}

impl CellMargins {
    /// The sides a `w:tblCellMar` or `w:tcMar` sets (`start` and `end` as
    /// newer Word writes them).
    pub(crate) fn read(el: Option<&Element>) -> Self {
        let side = |names: &[&str]| {
            let side = names.iter().find_map(|name| el?.child(name))?;
            match side.attr("type") {
                Some("nil") => Some(0),
                None | Some("dxa") => side.attr("w")?.parse().ok(),
                Some(_) => None,
            }
        };
        CellMargins {
            top: side(&["top"]),
            bottom: side(&["bottom"]),
            left: side(&["left", "start"]),
            right: side(&["right", "end"]),
        }
    }

    /// These margins with the sides they leave unset taken from `other`.
    pub(crate) fn or(self, other: Self) -> Self {
        CellMargins {
            top: self.top.or(other.top),
            bottom: self.bottom.or(other.bottom),
            left: self.left.or(other.left),
            right: self.right.or(other.right),
        }
    }
}

/// How a table looks, read from its `w:tblPr`, grid and cells.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Look {
    /// Each column's width as Typst, from the table's grid.
    pub(crate) columns: Vec<String>,
    /// `#table`'s other arguments: `inset`, `align`.
    pub(crate) args: Vec<(&'static str, String)>,
    /// The text size of every run in it, in points, when that differs
    /// from the body text's.
    pub(crate) size: Option<f64>,
    /// How far the table sits from the left margin, in twips (negative
    /// into it).
    pub(crate) indent: i64,
    /// Whether the table is centred between the margins.
    pub(crate) centred: bool,
}

/// What a table takes from the document around it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Body {
    /// The body text's size, in points.
    pub(crate) size: f64,
    /// The gap between its lines, in text sizes: Word adds it below a
    /// cell's last line too.
    pub(crate) leading: f64,
}

/// The look of the table `tbl`; `styles` holds each table style's cell
/// margins (`""` for the default table style).
pub(crate) fn look(tbl: &Element, styles: &HashMap<String, CellMargins>, body: Body) -> Look {
    let pr = tbl.child("tblPr");
    let style = pr.and_then(|p| p.child("tblStyle")).and_then(|s| s.attr("val")).unwrap_or_default();
    let style_margins = styles.get(style).or_else(|| styles.get("")).copied().unwrap_or_default();
    let margins = CellMargins::read(pr.and_then(|p| p.child("tblCellMar"))).or(style_margins).or(WORD_MARGINS);
    let rows: Vec<Vec<&Element>> =
        tbl.elements().filter(|e| e.name == "tr").map(|tr| tr.elements().filter(|e| e.name == "tc").collect()).collect();
    let cells = || rows.iter().flatten();
    // The cells' own margins, when they all agree (Word often writes them
    // on every cell instead of on the table).
    let own: Vec<CellMargins> = cells().map(|tc| CellMargins::read(tc.child("tcPr").and_then(|p| p.child("tcMar"))).or(margins)).collect();
    let margins = match own.split_first() {
        Some((first, rest)) if rest.iter().all(|m| m == first) => *first,
        _ => margins,
    };
    let size = text_size(tbl).filter(|size| (size - body.size).abs() > f64::EPSILON);
    let mut args = vec![("inset", inset(margins, body.leading * size.unwrap_or(body.size)))];
    args.extend(align(&rows).map(|align| ("align", align)));
    let indent = pr
        .and_then(|p| p.child("tblInd"))
        .filter(|i| i.attr("type").is_none_or(|t| t == "dxa"))
        .and_then(|i| i.attr("w")?.parse().ok())
        .unwrap_or(0);
    Look {
        columns: columns(tbl),
        args,
        size,
        indent,
        centred: pr.and_then(|p| p.child("jc")).and_then(|j| j.attr("val")) == Some("center"),
    }
}

/// `inset:` for cells with `margins`, the space Word adds below a cell's
/// last line shared out above and below it (cells are often centred).
fn inset(margins: CellMargins, leading: f64) -> String {
    let pt = |twips: Option<i64>| {
        #[expect(clippy::cast_precision_loss, reason = "a cell margin in twips")]
        let pt = twips.unwrap_or(0) as f64 / TWIPS_PER_PT;
        pt
    };
    let (top, bottom) = (pt(margins.top) + leading / 2.0, pt(margins.bottom) + leading / 2.0);
    let (left, right) = (pt(margins.left), pt(margins.right));
    let x = if (left - right).abs() < 0.05 { vec![format!("x: {}", points(left))] } else { vec![format!("left: {}", points(left)), format!("right: {}", points(right))] };
    let y = if (top - bottom).abs() < 0.05 {
        vec![format!("y: {}", points(top))]
    } else {
        vec![format!("top: {}", points(top)), format!("bottom: {}", points(bottom))]
    };
    format!("({})", [x, y].concat().join(", "))
}

/// The columns' widths from `w:tblGrid`: shares of the text width for a
/// table as wide as a share of it, else lengths.
fn columns(tbl: &Element) -> Vec<String> {
    let grid: Vec<u64> = tbl
        .child("tblGrid")
        .into_iter()
        .flat_map(Element::elements)
        .filter(|c| c.name == "gridCol")
        .filter_map(|c| c.attr("w")?.parse().ok())
        .collect();
    let total: u64 = grid.iter().sum();
    if total == 0 {
        return Vec::new();
    }
    let width = tbl.child("tblPr").and_then(|p| p.child("tblW"));
    match width.filter(|w| w.attr("type") == Some("pct")).and_then(|w| w.attr("w")) {
        Some(share) => {
            // Fiftieths of a percent, or `"100%"` as LibreOffice writes it.
            let percent = share.strip_suffix('%').map_or_else(|| share.parse::<f64>().ok().map(|s| s / 50.0), |p| p.parse().ok()).unwrap_or(100.0);
            #[expect(clippy::cast_precision_loss, reason = "column widths in twips")]
            let shares = grid.iter().map(|w| format!("{}%", super::template::decimal(*w as f64 / total as f64 * percent))).collect();
            shares
        }
        None => grid.iter().map(|w| cm(*w)).collect(),
    }
}

/// How cells line up, when Word lines them up other than top left: across
/// by row (every paragraph in a row's cells set alike), down for the whole
/// table (every cell alike).
fn align(rows: &[Vec<&Element>]) -> Option<String> {
    let cells = || rows.iter().flatten();
    let down = |tc: &Element| match tc.child("tcPr").and_then(|p| p.child("vAlign")).and_then(|v| v.attr("val")) {
        Some("center") => "horizon",
        Some("bottom") => "bottom",
        _ => "top",
    };
    let first = cells().next().map(|tc| down(tc));
    let down = first.filter(|first| cells().all(|tc| down(tc) == *first)).unwrap_or("top");
    let across: Vec<&str> = rows
        .iter()
        .map(|row| {
            let mut sides = row.iter().map(|tc| across(tc));
            let first = sides.next().unwrap_or("left");
            if sides.all(|side| side == first) { first } else { "left" }
        })
        .collect();
    let both = |across: &str| match (across, down) {
        ("left", "top") => "left".to_string(),
        ("left", down) => down.to_string(),
        (across, "top") => across.to_string(),
        (across, down) => format!("{across} + {down}"),
    };
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (y, side) in across.iter().enumerate().filter(|(_, side)| **side != "left") {
        match groups.iter_mut().find(|(s, _)| s == side) {
            Some((_, ys)) => ys.push(y),
            None => groups.push((side, vec![y])),
        }
    }
    match groups.as_slice() {
        [] if down == "top" => None,
        [] => Some(both("left")),
        [(side, ys)] if ys.len() == rows.len() => Some(both(side)),
        _ => {
            let branches: Vec<String> = groups
                .iter()
                .map(|(side, ys)| {
                    let test = match ys.as_slice() {
                        [y] => format!("y == {y}"),
                        _ => format!("y in ({})", ys.iter().map(usize::to_string).collect::<Vec<_>>().join(", ")),
                    };
                    format!("if {test} {{ {} }}", both(side))
                })
                .collect();
            Some(format!("(x, y) => {} else {{ {} }}", branches.join(" else "), both("left")))
        }
    }
}

/// How a cell's paragraphs line up across, when they all do alike.
fn across(tc: &Element) -> &'static str {
    let side = |p: &Element| match p.child("pPr").and_then(|p| p.child("jc")).and_then(|j| j.attr("val")) {
        Some("center") => "center",
        Some("right" | "end") => "right",
        _ => "left",
    };
    let mut sides = tc.elements().filter(|e| e.name == "p").map(side);
    let first = sides.next().unwrap_or("left");
    if sides.all(|s| s == first) { first } else { "left" }
}

/// The text size every run with text in `el` sets, in points; `None` when
/// one sets none (its style's then holds) or they differ.
pub(crate) fn text_size(el: &Element) -> Option<f64> {
    let mut sizes = run_sizes(el).into_iter();
    let first = sizes.next()??;
    sizes.all(|size| size == Some(first)).then_some(first)
}

/// Each run with text in `el`: the size it sets, in points.
pub(crate) fn run_sizes(el: &Element) -> Vec<Option<f64>> {
    fn walk(el: &Element, out: &mut Vec<Option<f64>>) {
        for child in el.elements() {
            if child.name == "r" {
                if child.elements().any(|e| e.name == "t" && !e.text().trim().is_empty()) {
                    out.push(size(child.child("rPr")));
                }
            } else if child.name != "pPr" {
                walk(child, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(el, &mut out);
    out
}

/// The size an `rPr` sets (`w:sz`, in half-points), in points.
pub(crate) fn size(rpr: Option<&Element>) -> Option<f64> {
    rpr?.child("sz")?.attr("val")?.parse::<f64>().ok().map(|half| half / 2.0)
}

/// `#pad(left: ..)` or `#align(center)` for a table's indent, when it has one.
pub(crate) fn place(look: &Look) -> Option<(&'static str, serde_json::Value)> {
    if look.centred {
        Some(("align", serde_json::json!([{ "name": null, "value": "center" }])))
    } else if look.indent.abs() >= NUDGE {
        Some(("pad", serde_json::json!([{ "name": "left", "value": signed_cm(look.indent) }])))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    const BODY: Body = Body { size: 11.0, leading: 0.2 };

    fn tbl(inner: &str) -> Element {
        let xml = format!(r#"<w:tbl xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{inner}</w:tbl>"#);
        parse(&xml).unwrap()
    }

    fn cell(pr: &str, p: &str) -> String {
        format!("<w:tc><w:tcPr>{pr}</w:tcPr><w:p>{p}<w:r><w:t>x</w:t></w:r></w:p></w:tc>")
    }

    #[test]
    fn a_table_without_margins_should_take_words_default_ones() {
        let look = look(&tbl(&format!("<w:tr>{}</w:tr>", cell("", ""))), &HashMap::new(), Body { size: 11.0, leading: 0.0 });
        assert_eq!(look.args, vec![("inset", "(x: 5.4pt, y: 0pt)".to_string())]);
        assert_eq!(look, Look { args: look.args.clone(), ..Look::default() });
    }

    #[test]
    fn cells_that_all_set_margins_should_set_the_tables_inset() {
        let mar = r#"<w:tcMar><w:top w:w="120" w:type="dxa"/><w:left w:w="180" w:type="dxa"/><w:bottom w:w="120" w:type="dxa"/><w:right w:w="180" w:type="dxa"/></w:tcMar>"#;
        let row = format!("<w:tr>{}{}</w:tr>", cell(mar, ""), cell(mar, ""));
        let look = look(&tbl(&row), &HashMap::new(), BODY);
        // 6pt each, and the line's 0.2 × 11pt shared out.
        assert_eq!(look.args[0], ("inset", "(x: 9pt, y: 7.1pt)".to_string()));
    }

    #[test]
    fn the_table_style_should_give_margins_the_table_leaves_out() {
        let styles = HashMap::from([(String::new(), CellMargins { left: Some(40), right: Some(80), top: Some(0), bottom: Some(0) })]);
        let look = look(&tbl(&format!("<w:tr>{}</w:tr>", cell("", ""))), &styles, Body { size: 11.0, leading: 0.0 });
        assert_eq!(look.args[0].1, "(left: 2pt, right: 4pt, y: 0pt)");
    }

    #[test]
    fn a_grid_should_give_column_widths_or_shares_for_a_share_wide_table() {
        let grid = r#"<w:tblGrid><w:gridCol w:w="1134"/><w:gridCol w:w="3402"/></w:tblGrid>"#;
        assert_eq!(look(&tbl(grid), &HashMap::new(), BODY).columns, vec!["2cm", "6cm"]);
        let wide = format!(r#"<w:tblPr><w:tblW w:w="5000" w:type="pct"/></w:tblPr>{grid}"#);
        assert_eq!(look(&tbl(&wide), &HashMap::new(), BODY).columns, vec!["25%", "75%"]);
    }

    #[test]
    fn a_centred_header_row_over_centred_cells_should_align_by_row() {
        let v = r#"<w:vAlign w:val="center"/>"#;
        let c = r#"<w:pPr><w:jc w:val="center"/></w:pPr>"#;
        let rows = format!("<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>", cell(v, c), cell(v, c), cell(v, ""), cell(v, ""));
        let look = look(&tbl(&rows), &HashMap::new(), BODY);
        assert_eq!(look.args[1], ("align", "(x, y) => if y == 0 { center + horizon } else { horizon }".to_string()));
    }

    #[test]
    fn a_table_all_one_way_should_align_all_its_cells() {
        let c = r#"<w:pPr><w:jc w:val="right"/></w:pPr>"#;
        let look = look(&tbl(&format!("<w:tr>{}</w:tr>", cell("", c))), &HashMap::new(), BODY);
        assert_eq!(look.args[1], ("align", "right".to_string()));
    }

    #[test]
    fn runs_all_one_size_should_size_the_table_and_its_indent_place_it() {
        let rows = r#"<w:tblPr><w:tblInd w:w="-1035" w:type="dxa"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t>a</w:t></w:r></w:p></w:tc></w:tr>"#;
        let look = look(&tbl(rows), &HashMap::new(), BODY);
        assert_eq!(look.size, Some(9.0));
        assert_eq!(look.indent, -1035);
        assert_eq!(place(&look).map(|(name, _)| name), Some("pad"));
    }

    #[test]
    fn a_run_without_a_size_should_leave_the_tables_size_alone() {
        let rows = r#"<w:tr><w:tc><w:p><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t>a</w:t></w:r><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr>"#;
        assert_eq!(look(&tbl(rows), &HashMap::new(), BODY).size, None);
    }
}
