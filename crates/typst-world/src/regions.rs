//! Where source ranges ended up on the page: the area of the rendered
//! document that the text, shapes and images produced by a range cover, for
//! showing a block's own rendering in the editor, and the text a range
//! produced (a citation as the bibliography style formats it, a heading
//! with its number).

use std::collections::HashMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use typst::introspection::{Location, Tag};
use typst::layout::{Abs, Frame, FrameItem, Point, Rect, Transform};
use typst::model::OutlineEntry;
use typst::text::{FontStyle, TextItem};
use typst::visualize::Paint;
use typst::syntax::{FileId, LinkedNode, Source, Span};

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

/// How a run of text is set: enough to give an editor heading the same look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    /// The font family, e.g. `Libertinus Serif`.
    pub family: String,
    /// Font size in points.
    pub size: f64,
    /// Weight, 100–900.
    pub weight: u16,
    /// Italic or oblique.
    pub italic: bool,
    /// The fill as `#rrggbb`, when it is a solid colour.
    pub color: Option<String>,
}

impl TextStyle {
    fn of(text: &TextItem) -> Self {
        let info = text.font.font().info();
        Self {
            family: info.family.clone(),
            size: text.size.to_pt(),
            weight: info.variant.weight.to_number(),
            italic: info.variant.style != FontStyle::Normal,
            color: match &text.fill {
                Paint::Solid(color) => Some(color.to_hex().to_string()),
                _ => None,
            },
        }
    }
}

/// The text a range produced, and the style of its main run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RangeText {
    /// The runs joined in reading order (see [`crate::Engine::texts`]).
    pub text: String,
    /// The style of the longest run (for a heading: its title, not its number).
    pub style: Option<TextStyle>,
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

/// A run of text as drawn: its text and style, and where its advance starts
/// and ends horizontally (glyph outlines would make neighbours look apart).
struct TextRun {
    text: String,
    style: TextStyle,
    start_x: Abs,
    end_x: Abs,
    /// The baseline's height on the page.
    baseline: Abs,
    size: Abs,
}

/// One drawn item: where it is on the page and which source it came from.
struct Drawn {
    bounds: Bounds,
    /// The source range it came from, when that's in `source` (template
    /// code, a package, Typst's own text such as heading numbers: `None`).
    range: Option<Range<usize>>,
    /// The text of a text run, how it is set, and its advance on the page.
    text: Option<TextRun>,
}

/// The source range of every span in one file, found in one walk of its
/// syntax tree. `Source::find` walks the tree from the root for each span,
/// which for a long page (a few hundred thousand glyphs) took seconds.
pub(crate) struct SpanIndex {
    id: FileId,
    ranges: HashMap<Span, Range<usize>>,
}

impl SpanIndex {
    pub(crate) fn new(source: &Source) -> Self {
        fn walk(node: &LinkedNode, ranges: &mut HashMap<Span, Range<usize>>) {
            if !node.span().is_detached() {
                ranges.entry(node.span()).or_insert_with(|| node.range());
            }
            for child in node.children() {
                walk(&child, ranges);
            }
        }
        let mut ranges = HashMap::new();
        walk(&LinkedNode::new(source.root()), &mut ranges);
        Self { id: source.id(), ranges }
    }

    /// The range `span` covers, if it is in this file.
    pub(crate) fn range(&self, span: Span) -> Option<Range<usize>> {
        if span.id() != Some(self.id) {
            return None;
        }
        self.ranges.get(&span).cloned()
    }
}

/// Collects the drawn items of `frame` (and the areas of its links into
/// `links`) whose spans point into `source`.
///
/// Items inside an outline entry are left out: an entry repeats a heading's
/// or a caption's content with the original spans, so a table would
/// otherwise also "end up" in the list of tables. `entries` holds the outline
/// entries open at this point (their start tag seen, not their end tag); they
/// still count towards `all`, the page's drawn area.
fn collect(
    frame: &Frame,
    ts: Transform,
    source: &SpanIndex,
    out: &mut Vec<Drawn>,
    all: &mut Option<Bounds>,
    links: &mut Vec<Bounds>,
    entries: &mut Vec<Location>,
) {
    for (pos, item) in frame.items() {
        let at = ts.pre_concat(Transform::translate(pos.x, pos.y));
        let mut text_run = None;
        let (rect, spans): (Rect, Vec<Span>) = match item {
            FrameItem::Group(group) => {
                collect(&group.frame, at.pre_concat(group.transform), source, out, all, links, entries);
                continue;
            }
            FrameItem::Tag(Tag::Start(elem, _)) => {
                if let Some(location) = elem.location().filter(|_| elem.is::<OutlineEntry>()) {
                    entries.push(location);
                }
                continue;
            }
            FrameItem::Tag(Tag::End(location, ..)) => {
                entries.retain(|open| open != location);
                continue;
            }
            _ if !entries.is_empty() => {
                if let FrameItem::Text(text) = item {
                    let bbox = text.bbox();
                    if let Some(bounds) = transformed(bbox, at) {
                        *all = Some(all.map_or(bounds, |b| b.union(bounds)));
                    }
                }
                continue;
            }
            FrameItem::Text(text) => {
                text_run = Some(TextRun {
                    text: text.text.to_string(),
                    style: TextStyle::of(text),
                    start_x: Point::zero().transform(at).x,
                    end_x: Point::new(text.width(), Abs::zero()).transform(at).x,
                    baseline: Point::zero().transform(at).y,
                    size: text.size,
                });
                (text.bbox(), text.glyphs.iter().map(|g| g.span.0).collect())
            }
            FrameItem::Shape(shape, span) => (shape.bbox(true), vec![*span]),
            FrameItem::Image(_, size, span) => (Rect { min: Point::zero(), max: size.to_point() }, vec![*span]),
            FrameItem::Link(_, size) => {
                links.extend(transformed(Rect { min: Point::zero(), max: size.to_point() }, at));
                continue;
            }
        };
        let Some(bounds) = transformed(rect, at) else { continue };
        *all = Some(all.map_or(bounds, |b| b.union(bounds)));
        // A text run's glyphs usually come from one or a few spans; resolve each once.
        let mut ranges = spans.iter().filter_map(|span| source.range(*span));
        let range = ranges.next().map(|first| ranges.fold(first, |acc, r| acc.start.min(r.start)..acc.end.max(r.end)));
        // Items from elsewhere (a package's function, template code) are kept
        // too: `regions` falls back on them for a call that draws nothing of
        // its own source, and `texts` reads their text.
        out.push(Drawn { bounds, range, text: text_run });
    }
}

/// The drawn items of one page and the area they cover (the text column, roughly).
struct PageItems {
    drawn: Vec<Drawn>,
    column: Option<Bounds>,
    height: Abs,
}

/// Vertical distance (points) within which items drawn by other files still
/// belong to the same block (see [`foreign_block`]).
const FOREIGN_GAP: f64 = 24.0;

/// For each of `ranges` (byte ranges into `source`), the area on each page
/// that the items it produced cover, at most one rectangle per page.
///
/// Horizontally each rectangle spans the page's whole drawn area (the text
/// column, roughly), so a block shows at the width it has on the page and
/// decorations a template draws around it aren't cut off; vertically it
/// spans the block's own items, plus `pad` points above and below.
///
/// A call to a package's function (a plugin's card, a template's box) often
/// draws nothing whose span is in `source`: everything comes from the
/// package. Such a block gets the items from other files that sit right
/// after the block before it (see [`foreign_block`]).
pub(crate) fn regions(
    pages: &[typst_layout::Page],
    source: &Source,
    ranges: &[(usize, usize)],
    pad: f64,
) -> Vec<Vec<PageRect>> {
    let index = SpanIndex::new(source);
    let pages: Vec<PageItems> = pages
        .iter()
        .map(|page| {
            let (mut drawn, mut column) = (Vec::new(), None);
            collect(&page.frame, Transform::identity(), &index, &mut drawn, &mut column, &mut Vec::new(), &mut Vec::new());
            PageItems { drawn, column, height: page.frame.height() }
        })
        .collect();
    let rect = |index: usize, block: Bounds| -> Option<PageRect> {
        let page = &pages[index];
        let column = page.column?;
        let top = (block.min.y.to_pt() - pad).max(0.0);
        let bottom = (block.max.y.to_pt() + pad).min(page.height.to_pt());
        Some(PageRect {
            page: index,
            x: column.min.x.to_pt(),
            y: top,
            width: (column.max.x - column.min.x).max(Abs::zero()).to_pt(),
            height: (bottom - top).max(0.0),
        })
    };
    // A requested range that draws nothing of its own (an `#import` line)
    // shouldn't claim the next call's output: of several in a row, the last
    // one before the next drawn block gets it.
    let draws_own = |&(start, end): &(usize, usize)| {
        pages.iter().any(|p| p.drawn.iter().any(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end)))
    };
    let silent: Vec<bool> = ranges.iter().map(|r| !draws_own(r)).collect();
    ranges
        .iter()
        .enumerate()
        .map(|(i, &(start, end))| {
            let mut rects: Vec<PageRect> = pages
                .iter()
                .enumerate()
                .filter_map(|(index, page)| {
                    let own = page.drawn.iter().filter(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end));
                    own.map(|d| d.bounds).reduce(Bounds::union).and_then(|block| rect(index, block))
                })
                .collect();
            // A later silent range with no drawn block in between takes the output instead.
            let later_silent = ranges.iter().zip(&silent).any(|(&(s, e), &quiet)| {
                quiet && s >= end && (s, e) != (start, end) && !own_between(&pages, end, s)
            });
            if rects.is_empty()
                && silent[i]
                && !later_silent
                && let Some((index, block)) = foreign_block(&pages, start, end)
            {
                rects.extend(rect(index, block));
            }
            rects
        })
        .collect()
}

/// Whether anything was drawn from the source between byte offsets `from` and `to`.
fn own_between(pages: &[PageItems], from: usize, to: usize) -> bool {
    pages.iter().any(|p| p.drawn.iter().any(|d| d.range.as_ref().is_some_and(|r| r.start >= from && r.end <= to)))
}

/// Where a block that drew nothing of its own source was laid out: the items
/// from other files (`range: None`) that follow the closest earlier block on
/// its page, each within [`FOREIGN_GAP`] of the one above and above the next
/// block. Without an earlier block on that page, the items that end just
/// before the next block. `None` when no such items are found.
fn foreign_block(pages: &[PageItems], start: usize, end: usize) -> Option<(usize, Bounds)> {
    let own = || {
        pages
            .iter()
            .enumerate()
            .flat_map(|(index, page)| page.drawn.iter().filter_map(move |d| d.range.clone().map(|r| (index, r, d.bounds))))
    };
    // The block before (latest end) and after (earliest start) in the source.
    let prev = own().filter(|(_, r, _)| r.end <= start).max_by(|a, b| a.1.end.cmp(&b.1.end).then(a.2.max.y.cmp(&b.2.max.y)));
    let next = own().filter(|(_, r, _)| r.start >= end).min_by(|a, b| a.1.start.cmp(&b.1.start).then(a.2.min.y.cmp(&b.2.min.y)));
    let index = prev.as_ref().or(next.as_ref())?.0;
    let page = &pages[index];
    let floor = prev.as_ref().filter(|p| p.0 == index).map(|p| p.2.max.y);
    let ceiling = next.as_ref().filter(|n| n.0 == index).map_or(page.height, |n| n.2.min.y);
    let gap = Abs::pt(FOREIGN_GAP);
    let mut candidates: Vec<Bounds> = page
        .drawn
        .iter()
        .filter(|d| d.range.is_none())
        .map(|d| d.bounds)
        .filter(|b| floor.is_none_or(|f| b.min.y >= f - Abs::pt(1.0)) && b.max.y <= ceiling + Abs::pt(1.0))
        .collect();
    let mut group: Option<Bounds> = None;
    if let Some(floor) = floor {
        // Down from the block before.
        candidates.sort_by_key(|b| b.min.y);
        for b in candidates {
            let reach = group.map_or(floor, |g| g.max.y) + gap;
            if b.min.y > reach {
                break;
            }
            group = Some(group.map_or(b, |g| g.union(b)));
        }
    } else {
        // Up from the block after (it is the first on its page).
        candidates.sort_by_key(|b| std::cmp::Reverse(b.max.y));
        for b in candidates {
            let reach = group.map_or(ceiling, |g| g.min.y) - gap;
            if b.max.y < reach {
                break;
            }
            group = Some(group.map_or(b, |g| g.union(b)));
        }
    }
    group.map(|g| (index, g))
}

/// Where an element (a heading, a reference) was laid out: its page and top.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Anchor {
    pub(crate) page: usize,
    pub(crate) x: Abs,
    pub(crate) y: Abs,
    /// A heading: text before it on its line (a number) belongs to it.
    pub(crate) heading: bool,
}

/// For each of `ranges` (byte ranges into `source`), the text its text runs
/// show and the style of its longest run.
///
/// The same source can show up more than once: a heading also appears in
/// the table of contents and in running headers. With an `anchor` (where
/// the element itself was laid out) only the text from there on counts;
/// without one, the first appearance. Either way the text is one cluster of
/// runs on consecutive lines. Runs apart on a line, or on the next line, are
/// joined with a space; a word hyphenated across lines is joined back.
pub(crate) fn texts(
    pages: &[typst_layout::Page],
    source: &Source,
    ranges: &[(usize, usize)],
    anchors: &[Option<Anchor>],
) -> Vec<RangeText> {
    let index = SpanIndex::new(source);
    // Runs inside each range, in reading order, with their page.
    let mut found: Vec<Vec<(usize, &Drawn)>> = vec![Vec::new(); ranges.len()];
    let (drawn, links): (Vec<Vec<Drawn>>, Vec<Vec<Bounds>>) = pages
        .iter()
        .map(|page| {
            let (mut drawn, mut links) = (Vec::new(), Vec::new());
            collect(&page.frame, Transform::identity(), &index, &mut drawn, &mut None, &mut links, &mut Vec::new());
            (drawn, links)
        })
        .unzip();
    for (page, items) in drawn.iter().enumerate() {
        for item in items.iter().filter(|item| item.text.is_some()) {
            let Some(range) = &item.range else { continue };
            for (i, &(start, end)) in ranges.iter().enumerate() {
                if range.start >= start && range.end <= end {
                    found[i].push((page, item));
                }
            }
        }
    }
    found
        .iter()
        .zip(anchors)
        .zip(ranges)
        .map(|((runs, anchor), &(start, end))| {
            let first = match anchor {
                Some(a) => runs.iter().position(|(page, d)| *page == a.page && d.bounds.max.y >= a.y - Abs::pt(1.0)),
                None => (!runs.is_empty()).then_some(0),
            };
            let Some(first) = first else {
                // A reference prints what its target gives (`Table 1`), so no
                // run points at it; it is a link, though, covering that text.
                return anchor.map(|a| linked_text(&drawn[a.page], &links[a.page], a)).unwrap_or_default();
            };
            // An element's own text can start with text from elsewhere on its
            // line: a heading number a template prints (`counter(heading)`).
            let mut line: Vec<(usize, &Drawn)> = Vec::new();
            if let (Some(Anchor { heading: true, .. }), Some((page, _)), Some(head_run)) =
                (anchor, runs.get(first), runs.get(first).and_then(|(_, d)| d.text.as_ref()))
            {
                let mut before: Vec<&Drawn> = drawn[*page]
                    .iter()
                    .filter(|d| !d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end))
                    .filter(|d| {
                        d.text.as_ref().is_some_and(|run| {
                            (run.baseline - head_run.baseline).abs() < head_run.size * 0.3
                                && run.end_x <= head_run.start_x + head_run.size * 0.2
                        })
                    })
                    .collect();
                before.sort_by(|a, b| {
                    let x = |d: &&Drawn| d.text.as_ref().map_or(Abs::zero(), |r| r.start_x);
                    x(a).to_pt().total_cmp(&x(b).to_pt())
                });
                // Only the runs right before the element, not the line's start (a list marker, say).
                let mut kept = Vec::new();
                let mut next_start = head_run.start_x;
                for d in before.iter().rev() {
                    let Some(run) = &d.text else { continue };
                    if next_start - run.end_x > head_run.size * 1.5 {
                        break;
                    }
                    next_start = run.start_x;
                    kept.push((*page, *d));
                }
                kept.reverse();
                line.extend(kept);
            }
            line.extend_from_slice(&runs[first..]);
            join(&line)
        })
        .collect()
}

/// The text inside the link that starts where `anchor` is (a reference).
fn linked_text(drawn: &[Drawn], links: &[Bounds], anchor: Anchor) -> RangeText {
    let near = |a: Abs, b: Abs| (a - b).abs() < Abs::pt(1.5);
    let Some(link) = links.iter().find(|l| near(l.min.x, anchor.x) && l.min.y <= anchor.y + Abs::pt(1.5) && l.max.y >= anchor.y - Abs::pt(1.5))
    else {
        return RangeText::default();
    };
    let inside: Vec<(usize, &Drawn)> = drawn
        .iter()
        .filter(|d| {
            let (x, y) = ((d.bounds.min.x + d.bounds.max.x) / 2.0, (d.bounds.min.y + d.bounds.max.y) / 2.0);
            d.text.is_some() && x >= link.min.x && x <= link.max.x && y >= link.min.y && y <= link.max.y
        })
        .map(|d| (0, d))
        .collect();
    join(&inside)
}

/// The text of the cluster of runs starting at `runs[0]`.
fn join(runs: &[(usize, &Drawn)]) -> RangeText {
    let mut text = String::new();
    let mut style: Option<TextStyle> = None;
    let mut longest = 0;
    let mut prev: Option<(usize, &Drawn)> = None;
    for &(page, item) in runs {
        let Some(run) = &item.text else { continue };
        if let Some((prev_page, Some(prev_run))) = prev.map(|(p, d)| (p, d.text.as_ref())) {
            let size = prev_run.size.max(run.size);
            let drop = run.baseline - prev_run.baseline;
            let same_line = drop.abs() < size * 0.3;
            let next_line = drop >= size * 0.3 && drop < size * 2.2;
            if prev_page != page || !(same_line || next_line) {
                break;
            }
            // Less than a space apart is one word (kerning, a style change).
            if next_line || run.start_x - prev_run.end_x > size * 0.15 {
                text.push(' ');
            }
        }
        text.push_str(&run.text);
        let length = run.text.trim().chars().count();
        if length >= longest {
            longest = length;
            style = Some(run.style.clone());
        }
        prev = Some((page, item));
    }
    // A soft hyphen (with the line break after it) joins the word back.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ").replace(" \u{ad} ", "").replace("\u{ad} ", "").replace('\u{ad}', "");
    RangeText { text, style }
}
