//! Where source ranges ended up on the page: the area of the rendered
//! document that the text, shapes and images produced by a range cover, for
//! showing a block's own rendering in the editor.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use typst::layout::{Abs, Frame, FrameItem, Point, Rect, Transform};
use typst::syntax::{Source, Span};

/// A rectangle on a page of the compiled document, in points from the page's
/// top left corner (the units of the page SVG's `viewBox`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageRect {
    /// Zero-based page index.
    pub page: usize,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
}

/// A rectangle being grown point by point.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
}

impl Bounds {
    fn of(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        points.into_iter().fold(None, |acc: Option<Self>, p| {
            Some(match acc {
                None => Self { min: p, max: p },
                Some(b) => Self { min: b.min.min(p), max: b.max.max(p) },
            })
        })
    }

    fn union(self, other: Self) -> Self {
        Self { min: self.min.min(other.min), max: self.max.max(other.max) }
    }
}

/// The page-space bounds of `rect` drawn at `ts` (all four corners, so
/// rotated and skewed groups are covered).
fn transformed(rect: Rect, ts: Transform) -> Option<Bounds> {
    let Rect { min, max } = rect;
    let corners = [min, Point::new(max.x, min.y), Point::new(min.x, max.y), max];
    Bounds::of(corners.map(|p| p.transform(ts)))
}

/// One drawn item: where it is on the page and which source it came from.
struct Drawn {
    bounds: Bounds,
    range: Range<usize>,
}

/// Collects the drawn items of `frame` whose spans point into `source`.
fn collect(frame: &Frame, ts: Transform, source: &Source, out: &mut Vec<Drawn>, all: &mut Option<Bounds>) {
    for (pos, item) in frame.items() {
        let at = ts.pre_concat(Transform::translate(pos.x, pos.y));
        let (rect, spans): (Rect, Vec<Span>) = match item {
            FrameItem::Group(group) => {
                collect(&group.frame, at.pre_concat(group.transform), source, out, all);
                continue;
            }
            FrameItem::Text(text) => (text.bbox(), text.glyphs.iter().map(|g| g.span.0).collect()),
            FrameItem::Shape(shape, span) => (shape.bbox(true), vec![*span]),
            FrameItem::Image(_, size, span) => (Rect { min: Point::zero(), max: size.to_point() }, vec![*span]),
            FrameItem::Link(..) | FrameItem::Tag(_) => continue,
        };
        let Some(bounds) = transformed(rect, at) else { continue };
        *all = Some(all.map_or(bounds, |b| b.union(bounds)));
        // A text run's glyphs usually come from one or a few spans; resolve each once.
        let mut ranges = spans
            .iter()
            .filter(|span| span.id() == Some(source.id()))
            .filter_map(|span| source.find(*span).map(|node| node.range()));
        let Some(first) = ranges.next() else { continue };
        let range = ranges.fold(first, |acc, r| acc.start.min(r.start)..acc.end.max(r.end));
        out.push(Drawn { bounds, range });
    }
}

/// For each of `ranges` (byte ranges into `source`), the area on each page
/// that the items it produced cover, at most one rectangle per page.
///
/// Horizontally each rectangle spans the page's whole drawn area (the text
/// column, roughly), so a block shows at the width it has on the page and
/// decorations a template draws around it aren't cut off; vertically it
/// spans the block's own items, plus `pad` points above and below.
pub(crate) fn regions(
    pages: &[typst_layout::Page],
    source: &Source,
    ranges: &[(usize, usize)],
    pad: f64,
) -> Vec<Vec<PageRect>> {
    let mut result = vec![Vec::new(); ranges.len()];
    for (index, page) in pages.iter().enumerate() {
        let mut drawn = Vec::new();
        let mut all = None;
        collect(&page.frame, Transform::identity(), source, &mut drawn, &mut all);
        let Some(column) = all else { continue };
        for (rects, &(start, end)) in result.iter_mut().zip(ranges) {
            let inside = drawn.iter().filter(|d| d.range.start >= start && d.range.end <= end);
            let Some(block) = inside.map(|d| d.bounds).reduce(Bounds::union) else { continue };
            let top = (block.min.y.to_pt() - pad).max(0.0);
            let bottom = (block.max.y.to_pt() + pad).min(page.frame.height().to_pt());
            rects.push(PageRect {
                page: index,
                x: column.min.x.to_pt(),
                y: top,
                width: (column.max.x - column.min.x).max(Abs::zero()).to_pt(),
                height: (bottom - top).max(0.0),
            });
        }
    }
    result
}
