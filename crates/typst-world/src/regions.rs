//! Where source ranges ended up on the page: the area of the rendered
//! document that the text, shapes and images produced by a range cover, for
//! showing a block's own rendering in the editor, and the text a range
//! produced (a citation as the bibliography style formats it, a heading
//! with its number).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use typst::introspection::{Location, Tag};
use typst::layout::{Abs, Frame, FrameItem, Point, Rect, Transform};
use typst::model::OutlineEntry;
use typst::text::{FontStyle, TextItem};
use typst::visualize::Paint;
use typst::syntax::{FileId, LinkedNode, Source, Span, SyntaxKind, VirtualRoot, ast};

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
    /// The block filled this whole page and drew nothing of its own source
    /// on it (a template's cover or title page), so the rectangle is the page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// The page has several text columns and the rectangle is the block's
    /// own column, narrower than the page's text (see [`text_columns`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub column: bool,
}

/// [`crate::Engine::editor_regions`]: where blocks are, and the page images
/// the editor should crop them from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditorRegions {
    /// For each range, as [`crate::Engine::regions`] gives them.
    pub rects: Vec<Vec<PageRect>>,
    /// Pages whose crops should come from another image: the page without
    /// the boxes the cropped blocks sit in. Other pages: the preview's image.
    pub pages: Vec<PlainPage>,
    /// Where the document's text sits across its pages; `None` when nothing
    /// is drawn.
    #[serde(default, rename = "textArea", skip_serializing_if = "Option::is_none")]
    pub text_area: Option<TextArea>,
}

/// The widest drawn area of a document's pages (its text area, roughly),
/// in points: enough to lay the document out again with another text width
/// and the same margins.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextArea {
    /// The width of the page it is on.
    pub page_width: f64,
    /// From the page's left edge to the area.
    pub left: f64,
    /// From the area to the page's right edge.
    pub right: f64,
}

/// A page's SVG for the editor's crops (see [`EditorRegions::pages`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlainPage {
    /// Zero-based page index.
    pub page: usize,
    /// The page as SVG, without the boxes around cropped blocks.
    pub svg: String,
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
    /// It came from another file of the project (an `#include`d chapter).
    project: bool,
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

    /// Whether `span` is in another file of the project (an `#include`d
    /// chapter), not in this one or a package.
    fn is_other_project_file(&self, span: Span) -> bool {
        span.id().is_some_and(|id| id != self.id && matches!(id.root(), VirtualRoot::Project))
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
        let project = spans.iter().any(|span| source.is_other_project_file(*span));
        out.push(Drawn { bounds, range, text: text_run, project });
    }
}

/// Where the text from `span` is drawn: the start of its first glyph on each
/// page that has one, as page index and page-space point. A glyph inside an
/// outline entry repeats a heading's or a caption's text with its original
/// span, so the entries' copies are used only when the text is drawn nowhere
/// else. (`typst_ide::jump_from_cursor` takes the first glyph of each page,
/// so a heading on the page of its table of contents led to its entry.)
pub(crate) fn span_points(pages: &[typst_layout::Page], span: Span) -> Vec<(usize, Point)> {
    let mut own = Vec::new();
    let mut copies = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let mut found = SpanFound::default();
        find_glyph(&page.frame, Transform::identity(), span, &mut Vec::new(), &mut found);
        own.extend(found.own.map(|point| (index, point)));
        copies.extend(found.copy.map(|point| (index, point)));
    }
    if own.is_empty() { copies } else { own }
}

/// The first glyph of a span on a page, outside and inside outline entries.
#[derive(Default)]
struct SpanFound {
    own: Option<Point>,
    copy: Option<Point>,
}

/// Walks `frame` (drawn at `ts`) for [`span_points`]; `entries` holds the
/// outline entries open at this point, as in [`collect`]. Stops once a glyph
/// outside any entry is found.
fn find_glyph(frame: &Frame, ts: Transform, span: Span, entries: &mut Vec<Location>, found: &mut SpanFound) {
    for (pos, item) in frame.items() {
        if found.own.is_some() {
            return;
        }
        let at = ts.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => find_glyph(&group.frame, at.pre_concat(group.transform), span, entries, found),
            FrameItem::Tag(Tag::Start(elem, _)) => {
                if let Some(location) = elem.location().filter(|_| elem.is::<OutlineEntry>()) {
                    entries.push(location);
                }
            }
            FrameItem::Tag(Tag::End(location, ..)) => entries.retain(|open| open != location),
            FrameItem::Text(text) => {
                let mut x = Abs::zero();
                for glyph in &text.glyphs {
                    if glyph.span.0 == span {
                        let point = Point::new(x, Abs::zero()).transform(at);
                        let slot = if entries.is_empty() { &mut found.own } else { &mut found.copy };
                        slot.get_or_insert(point);
                        break;
                    }
                    x += glyph.x_advance.at(text.size);
                }
            }
            _ => {}
        }
    }
}

/// The drawn items of one page and the area they cover (the text column, roughly).
struct PageItems {
    drawn: Vec<Drawn>,
    column: Option<Bounds>,
    /// The text columns inside `column`, left to right, when the page has
    /// more than one (see [`text_columns`]); empty for a single column.
    columns: Vec<(Abs, Abs)>,
    width: Abs,
    height: Abs,
}

/// Lines wider than this share of the drawn area span the page: a
/// single-column page is mostly such lines.
const SPANNING: f64 = 0.7;
/// The narrowest gap between text runs (points) that separates columns.
const GUTTER: f64 = 6.0;
/// The fewest text runs a column needs, so a stray label isn't one.
const COLUMN_RUNS: usize = 3;
/// The narrowest column, as a share of the drawn area.
const MIN_COLUMN: f64 = 0.2;

/// The text columns of a page, found from where its text runs sit: when
/// most runs are narrower than [`SPANNING`] of the drawn area and their
/// horizontal extents leave gaps of at least [`GUTTER`], each covered stretch
/// with [`COLUMN_RUNS`] runs or more is a column. Empty when the page has one
/// column (or too little text to tell).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "positions in whole points, clamped to the drawn area"
)]
fn text_columns(drawn: &[Drawn], area: Option<Bounds>) -> Vec<(Abs, Abs)> {
    let Some(area) = area else { return Vec::new() };
    let full = (area.max.x - area.min.x).to_pt();
    let runs: Vec<(Abs, Abs)> = drawn
        .iter()
        .filter_map(|d| d.text.as_ref().map(|t| (t.start_x.min(t.end_x), t.start_x.max(t.end_x))))
        .filter(|(start, end)| end > start)
        .collect();
    let narrow: Vec<(Abs, Abs)> = runs.iter().copied().filter(|(start, end)| (*end - *start).to_pt() <= full * SPANNING).collect();
    if runs.len() < COLUMN_RUNS * 2 || narrow.len() * 2 < runs.len() {
        return Vec::new();
    }
    // How many runs cover each point across the area. A gutter may still be
    // crossed by a few runs: a short centred title line, a wide figure's
    // caption. Those would otherwise join the columns into one.
    let crossing = (narrow.len() / 20).max(2);
    let points = |x: Abs| ((x - area.min.x).to_pt().max(0.0) as usize).min(full as usize);
    let mut cover = vec![0_usize; full as usize + 1];
    for (start, end) in &narrow {
        for count in &mut cover[points(*start)..=points(*end)] {
            *count += 1;
        }
    }
    // Stretches covered by more than `crossing` runs, joined across gaps
    // narrower than a gutter.
    let slack = GUTTER as usize;
    let mut stretches: Vec<(usize, usize)> = Vec::new();
    for (x, _) in cover.iter().enumerate().filter(|(_, count)| **count > crossing) {
        match stretches.last_mut() {
            Some(last) if x - last.1 <= slack => last.1 = x,
            _ => stretches.push((x, x)),
        }
    }
    // A column holds the runs that start in its stretch and end before the
    // next one starts (a line crossing a gutter belongs to neither); its
    // extent is theirs. A column is a fifth of the area or more, so a
    // table's cells aren't columns.
    let columns: Vec<(Abs, Abs)> = stretches
        .iter()
        .enumerate()
        .filter_map(|(i, &(from, to))| {
            let next = stretches.get(i + 1).map_or(usize::MAX, |s| s.0);
            let inside: Vec<&(Abs, Abs)> = narrow
                .iter()
                .filter(|(start, end)| {
                    let (start, end) = (points(*start), points(*end));
                    start + slack >= from && start <= to + slack && end < next
                })
                .collect();
            let start = inside.iter().map(|run| run.0).min()?;
            let end = inside.iter().map(|run| run.1).max()?;
            (inside.len() >= COLUMN_RUNS && (end - start).to_pt() >= full * MIN_COLUMN).then_some((start, end))
        })
        .collect();
    if columns.len() < 2 { Vec::new() } else { columns }
}

/// The horizontal extent a block's crop should have on `page`: its own text
/// column when the page has several and the block sits inside one, else the
/// page's whole drawn area; and whether it is a column.
fn crop_extent(page: &PageItems, block: Bounds) -> Option<(Abs, Abs, bool)> {
    let area = page.column?;
    let own = page.columns.iter().find(|(start, end)| {
        let slack = Abs::pt(GUTTER);
        block.min.x >= *start - slack && block.max.x <= *end + slack
    });
    Some(own.map_or((area.min.x, area.max.x, false), |&(start, end)| (start, end, true)))
}

/// The bounds of a block's `own` items in each text column of `page`, left
/// to right, when they sit in more than one; `None` when the page has one
/// column, the block one, or an item spans columns (a wide figure).
fn column_pieces(page: &PageItems, own: &[Bounds]) -> Option<Vec<Bounds>> {
    if page.columns.is_empty() {
        return None;
    }
    let slack = Abs::pt(GUTTER);
    let mut pieces: Vec<Option<Bounds>> = vec![None; page.columns.len()];
    for item in own {
        let column = page.columns.iter().position(|(start, end)| item.min.x >= *start - slack && item.max.x <= *end + slack)?;
        let piece = &mut pieces[column];
        *piece = Some(piece.map_or(*item, |b| b.union(*item)));
    }
    let pieces: Vec<Bounds> = pieces.into_iter().flatten().collect();
    (pieces.len() > 1).then_some(pieces)
}

/// Vertical distance (points) within which items drawn by other files still
/// belong to the same block (see [`foreign_block`]).
const FOREIGN_GAP: f64 = 24.0;

/// For each of `ranges` (byte ranges into `source`), the area on each page
/// that the items it produced cover, at most one rectangle per page.
///
/// Horizontally each rectangle spans the block's text column (see
/// [`text_columns`]), or the page's whole drawn area on a single-column page,
/// so a block shows at the width it has on the page and decorations a
/// template draws around it aren't cut off; vertically it spans the block's
/// own items, plus `pad` points above and below. A rectangle the next page
/// repeats exactly (a subslide) is left out.
///
/// A call to a package's function (a plugin's card, a template's box) often
/// draws nothing whose span is in `source`: everything comes from the
/// package. Such a block gets the whole pages it filled (see
/// [`foreign_pages`], marked [`PageRect::whole`]), or else the items from
/// other files that sit right after the block before it (see
/// [`foreign_block`]).
pub(crate) fn regions(
    pages: &[typst_layout::Page],
    source: &Source,
    ranges: &[(usize, usize)],
    pad: f64,
) -> Vec<Vec<PageRect>> {
    let index = SpanIndex::new(source);
    rects_of(&page_items(pages, &index), source, ranges, pad)
}

/// [`regions`], plus the pages whose editor image should leave out the
/// boxes that cropped blocks sit in (see [`backdrops`]): each such page with
/// those shapes taken out. The preview keeps the real pages.
pub(crate) fn editor_regions(pages: &[typst_layout::Page], source: &Source, ranges: &[(usize, usize)], pad: f64) -> Found {
    let index = SpanIndex::new(source);
    let items = page_items(pages, &index);
    let rects = rects_of(&items, source, ranges, pad);
    let text_area = items
        .iter()
        .filter_map(|page| own_area(page).map(|area| (page, area)))
        .max_by(|(_, a), (_, b)| (a.max.x - a.min.x).to_pt().total_cmp(&(b.max.x - b.min.x).to_pt()))
        .map(|(page, area)| TextArea {
            page_width: page.width.to_pt(),
            left: area.min.x.to_pt(),
            right: (page.width - area.max.x).to_pt(),
        });
    let mut plain = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        let crops: Vec<(usize, usize)> = rects
            .iter()
            .zip(ranges)
            .filter(|(rects, _)| rects.iter().any(|r| r.page == number && !r.whole))
            .map(|(_, &range)| range)
            .collect();
        if crops.is_empty() {
            continue;
        }
        let drop = backdrops(&page.frame, &items[number], &index, source, &crops);
        if drop.is_empty() {
            continue;
        }
        let mut page = page.clone();
        strip_shapes(&mut page.frame, &drop, &mut 0);
        plain.push((number, page));
    }
    Found { rects, plain, text_area }
}

/// Where the document's own content sits on `page`, kept inside the page:
/// what a template draws by itself (a cover's background, often running past
/// the edges to bleed) would give the editor's relayout negative margins and
/// cut off the left of every block. `None` on a page with nothing of the
/// document's own.
fn own_area(page: &PageItems) -> Option<Bounds> {
    let own = page.drawn.iter().filter(|d| d.range.is_some()).map(|d| d.bounds).reduce(Bounds::union)?;
    let (left, right) = (own.min.x.max(Abs::zero()), own.max.x.min(page.width));
    (right > left).then(|| Bounds { min: Point::new(left, own.min.y), max: Point::new(right, own.max.y) })
}

/// What [`editor_regions`] found, before the plain pages become SVG.
pub(crate) struct Found {
    pub(crate) rects: Vec<Vec<PageRect>>,
    /// Pages with the boxes around cropped blocks taken out, by index.
    pub(crate) plain: Vec<(usize, typst_layout::Page)>,
    pub(crate) text_area: Option<TextArea>,
}

/// The drawn items of each page (see [`collect`]) and its text columns.
fn page_items(pages: &[typst_layout::Page], index: &SpanIndex) -> Vec<PageItems> {
    pages
        .iter()
        .map(|page| {
            let (mut drawn, mut column) = (Vec::new(), None);
            collect(&page.frame, Transform::identity(), index, &mut drawn, &mut column, &mut Vec::new(), &mut Vec::new());
            let columns = text_columns(&drawn, column);
            PageItems { drawn, column, columns, width: page.frame.width(), height: page.frame.height() }
        })
        .collect()
}

/// A shape as drawn on the page, in drawing order (see [`shapes_of`]).
struct ShapeAt {
    bounds: Option<Bounds>,
    span: Span,
    /// Which frame it is in, numbered in drawing order: a block's fill and
    /// its border lines are in the same frame, with the same span.
    frame: usize,
}

/// Every shape in `frame`, groups included, in drawing order: the order
/// [`strip_shapes`] counts them in.
fn shapes_of(frame: &Frame, ts: Transform, out: &mut Vec<ShapeAt>, frames: &mut usize) {
    let id = *frames;
    *frames += 1;
    for (pos, item) in frame.items() {
        let at = ts.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => shapes_of(&group.frame, at.pre_concat(group.transform), out, frames),
            FrameItem::Shape(shape, span) => out.push(ShapeAt { bounds: transformed(shape.bbox(true), at), span: *span, frame: id }),
            _ => {}
        }
    }
}

/// Takes the shapes numbered in `drop` (in [`shapes_of`]'s order) out of `frame`.
fn strip_shapes(frame: &mut Frame, drop: &HashSet<usize>, next: &mut usize) {
    frame.retain(|item| match item {
        FrameItem::Group(group) => {
            strip_shapes(&mut group.frame, drop, next);
            true
        }
        FrameItem::Shape(..) => {
            let number = *next;
            *next += 1;
            !drop.contains(&number)
        }
        _ => true,
    });
}

/// Shapes too big to be a box around a block (a page background) take at
/// least this share of the page.
const PAGE_SIZED: f64 = 0.9;

/// The shapes (numbered as [`shapes_of`] counts them) of the boxes that the
/// blocks `crops` sit in, from calls around them in the source: a template's
/// `#theorem[..]` drawing a filled, bordered box around a math block in its
/// body. The editor shows such a call as its own box, so on the crop the
/// box's fill would only cover the editor's background (and turn dark in
/// dark mode). A shape counts when it holds the block's own items, isn't
/// drawn by the block itself, and holds nothing drawn from outside the
/// top-level block of the source the block is in. A top-level block keeps
/// everything: what it sits in isn't shown by the editor. The fill's border
/// lines go with it (the same frame and span). Only text from the body
/// counts as drawn from outside: a box defined by a `#let` elsewhere in the
/// file draws its fill from there, and a title passed to it prints with the
/// span of the `#title` in the `#let`.
fn backdrops(frame: &Frame, page: &PageItems, index: &SpanIndex, source: &Source, crops: &[(usize, usize)]) -> HashSet<usize> {
    let mut shapes = Vec::new();
    shapes_of(frame, Transform::identity(), &mut shapes, &mut 0);
    let page_area = page.width.to_pt() * page.height.to_pt();
    let slack = Abs::pt(1.0);
    let inside = |inner: Bounds, outer: Bounds| {
        inner.min.x >= outer.min.x - slack
            && inner.min.y >= outer.min.y - slack
            && inner.max.x <= outer.max.x + slack
            && inner.max.y <= outer.max.y + slack
    };
    let mut drop = HashSet::new();
    for &(start, end) in crops {
        let Some(top) = enclosing_top_level(source, start, end) else { continue };
        let Some(block) = page
            .drawn
            .iter()
            .filter(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end))
            .map(|d| d.bounds)
            .reduce(Bounds::union)
        else {
            continue;
        };
        for (number, shape) in shapes.iter().enumerate() {
            let Some(bounds) = shape.bounds else { continue };
            let area = (bounds.max.x - bounds.min.x).to_pt() * (bounds.max.y - bounds.min.y).to_pt();
            let own = index.range(shape.span).is_some_and(|r| r.start >= start && r.end <= end);
            if own || area >= PAGE_SIZED * page_area || !inside(block, bounds) {
                continue;
            }
            let beyond = page.drawn.iter().any(|d| {
                d.text.is_some()
                    && inside(d.bounds, bounds)
                    // A run's range may join glyphs from a `#let` with the body's.
                    && d.range.as_ref().is_some_and(|r| (r.end <= top.start || r.start >= top.end) && !in_definition(source, r))
            });
            if !beyond {
                drop.insert(number);
            }
        }
    }
    let boxes: HashSet<(usize, Span)> = drop.iter().map(|&n| (shapes[n].frame, shapes[n].span)).collect();
    drop.extend(
        shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.span.is_detached() && boxes.contains(&(s.frame, s.span)))
            .map(|(n, _)| n),
    );
    drop
}

/// Whether `range` is inside a top-level definition or rule of `source`
/// (`#let`, `#set`, `#show`, `#import`) rather than in the body.
fn in_definition(source: &Source, range: &Range<usize>) -> bool {
    LinkedNode::new(source.root()).children().any(|node| {
        matches!(node.kind(), SyntaxKind::LetBinding | SyntaxKind::SetRule | SyntaxKind::ShowRule | SyntaxKind::ModuleImport)
            && node.range().start <= range.start
            && node.range().end >= range.end
    })
}

/// The top-level node of `source` that holds `start..end` and more, when the
/// range is nested in one (a block in a call's body); `None` for a
/// top-level block.
fn enclosing_top_level(source: &Source, start: usize, end: usize) -> Option<Range<usize>> {
    LinkedNode::new(source.root())
        .children()
        .map(|node| node.range())
        .find(|range| range.start <= start && range.end >= end && *range != (start..end))
}

/// The lowest bottom edge of what is drawn wholly above `block`, and the
/// highest top edge of what is drawn wholly below it, among items that
/// overlap `left..right` horizontally.
fn neighbours(page: &PageItems, block: Bounds, left: Abs, right: Abs) -> (Option<Abs>, Option<Abs>) {
    let beside = page.drawn.iter().map(|d| d.bounds).filter(|b| b.max.x > left && b.min.x < right);
    beside.fold((None, None), |(above, below): (Option<Abs>, Option<Abs>), b| {
        if b.max.y <= block.min.y {
            (Some(above.map_or(b.max.y, |y| y.max(b.max.y))), below)
        } else if b.min.y >= block.max.y {
            (above, Some(below.map_or(b.min.y, |y| y.min(b.min.y))))
        } else {
            (above, below)
        }
    })
}

/// The rectangles of [`regions`], from the pages' drawn items.
fn rects_of(pages: &[PageItems], source: &Source, ranges: &[(usize, usize)], pad: f64) -> Vec<Vec<PageRect>> {
    let setup = setup_end(source);
    let rect = |index: usize, block: Bounds| -> Option<PageRect> {
        let page = &pages[index];
        let (left, right, column) = crop_extent(page, block)?;
        let (above, below) = neighbours(page, block, left, right);
        // The pad goes at most halfway to the output above and below, so
        // tight paragraph spacing doesn't show slivers of the next lines.
        let top = (block.min.y.to_pt() - pad).max(above.map_or(0.0, |y| y.to_pt().midpoint(block.min.y.to_pt())));
        let bottom = (block.max.y.to_pt() + pad)
            .min(below.map_or(page.height.to_pt(), |y| y.to_pt().midpoint(block.max.y.to_pt())));
        Some(PageRect {
            page: index,
            x: left.to_pt(),
            y: top,
            width: (right - left).max(Abs::zero()).to_pt(),
            height: (bottom - top).max(0.0),
            whole: false,
            column,
        })
    };
    let whole = |index: usize| PageRect {
        page: index,
        x: 0.0,
        y: 0.0,
        width: pages[index].width.to_pt(),
        height: pages[index].height.to_pt(),
        whole: true,
        column: false,
    };
    // A requested range that draws nothing of its own (an `#import` line)
    // shouldn't claim the next call's output: of several in a row, the last
    // one before the next drawn block gets it.
    let draws_own = |&(start, end): &(usize, usize)| {
        pages.iter().any(|p| p.drawn.iter().any(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end)))
    };
    let silent: Vec<bool> = ranges.iter().map(|r| !draws_own(r)).collect();
    // Comments and setup statements draw no output of their own, so they
    // claim none and don't hold it back from the call after them.
    let setup_only: Vec<bool> = ranges.iter().zip(&silent).map(|(&r, &quiet)| quiet && only_setup(source, r)).collect();
    let claimed = whole_page_claims(pages, source, setup, ranges, &silent, &setup_only);
    ranges
        .iter()
        .enumerate()
        .map(|(i, &(start, end))| {
            let mut rects: Vec<PageRect> = pages
                .iter()
                .enumerate()
                .flat_map(|(index, page)| {
                    let own: Vec<Bounds> = page
                        .drawn
                        .iter()
                        .filter(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end))
                        .map(|d| d.bounds)
                        .collect();
                    // A block that flows from one column into the next gets a
                    // crop per column, in reading order: the union of its
                    // pieces would take in whatever is beside them.
                    let pieces = column_pieces(page, &own)
                        .unwrap_or_else(|| own.iter().copied().reduce(Bounds::union).into_iter().collect());
                    pieces.into_iter().filter_map(move |block| rect(index, block))
                })
                .collect();
            // A later silent range with no drawn block in between takes the output instead.
            let later_silent = ranges.iter().zip(silent.iter().zip(&setup_only)).any(|(&(s, e), (&quiet, &skip))| {
                quiet && !skip && s >= end && (s, e) != (start, end) && !own_between(pages, end, s)
            });
            if rects.is_empty() && silent[i] && !setup_only[i] {
                if !claimed[i].is_empty() {
                    rects.extend(claimed[i].iter().map(|&page| whole(page)));
                } else if !later_silent && let Some((index, block)) = foreign_block(pages, start, end) {
                    rects.extend(rect(index, block));
                }
            }
            without_repeats(&mut rects, pages, start, end);
            rects
        })
        .collect()
}

/// The whole pages each range filled (see [`foreign_pages`]). Silent ranges
/// in a row with only comments or setup statements between them (`#cover`,
/// `#decl-page`, `#outline-page`) share the pages between the blocks around
/// them in order: one page each, and the last takes the rest; with fewer
/// pages than calls, the last calls get one each. When other source that
/// could have drawn but didn't (text in a missing font) sits just before the
/// run, the pages are counted from the back instead; just after it, the
/// last call takes one page; on both sides, the run claims nothing. Ranges
/// that only set up the document or hold comments (see [`only_setup`]) are
/// passed over: they claim nothing. An `#include` is a run of its own and
/// claims every page with something from another file of the project on
/// it. Each run claims only pages after the ones claimed before it. Ranges
/// out of source order claim nothing.
fn whole_page_claims(
    pages: &[PageItems],
    source: &Source,
    setup: usize,
    ranges: &[(usize, usize)],
    silent: &[bool],
    skip: &[bool],
) -> Vec<Vec<usize>> {
    let mut claimed = vec![Vec::new(); ranges.len()];
    if !ranges.windows(2).all(|pair| pair[0].1 <= pair[1].0) {
        return claimed;
    }
    let calls: Vec<usize> = (0..ranges.len()).filter(|&i| !skip[i]).collect();
    let mut floor = 0;
    let mut k = 0;
    while k < calls.len() {
        let first = calls[k];
        if !silent[first] {
            k += 1;
            continue;
        }
        let is_include = |call: usize| source.text().get(ranges[call].0..ranges[call].1).is_some_and(|text| text.trim_start().starts_with("#include"));
        // An `#include` is a run of its own: its pages are the ones with its file on them.
        let includes = is_include(first);
        let mut end = k;
        while let Some(&next) = calls.get(end + 1) {
            let gap = (ranges[calls[end]].1, ranges[next].0);
            if includes || is_include(next) || !silent[next] || own_between(pages, gap.0, gap.1) || !only_setup(source, gap) {
                break;
            }
            end += 1;
        }
        let run = &calls[k..=end];
        let last = run[run.len() - 1];
        let foreign = foreign_pages(pages, source, setup, (ranges[first].0, ranges[last].1), includes);
        let filled: Vec<usize> = foreign.pages.into_iter().filter(|&page| page >= floor).collect();
        // Source between the run and the blocks drawn around it that could
        // have drawn (an `#abstract[..]` whose text is in a missing font)
        // may have filled some of these pages too.
        let clean_before = only_setup(source, (foreign.before, ranges[first].0));
        let clean_after = only_setup(source, (ranges[last].1, foreign.after));
        let mut taken = None;
        if includes {
            // Its pages show its file: all of them.
            taken = filled.last().copied();
            claimed[first] = filled;
        } else if clean_before && filled.len() >= run.len() {
            // From the front, one page each; the last takes the rest when
            // nothing else can have drawn after it.
            for (&call, &page) in run.iter().zip(&filled) {
                claimed[call] = vec![page];
                taken = Some(page);
            }
            if clean_after && filled.len() > run.len() {
                claimed[last] = filled[run.len() - 1..].to_vec();
                taken = filled.last().copied();
            }
        } else if clean_before || clean_after {
            // From the back, one page each: with fewer pages than calls, the
            // calls nearest the next drawn block made them.
            for (&call, &page) in run.iter().rev().zip(filled.iter().rev()) {
                claimed[call] = vec![page];
                taken = taken.or(Some(page));
            }
        }
        if let Some(page) = taken {
            floor = page + 1;
        }
        k = end + 1;
    }
    claimed
}

/// Whether the source in `start..end` holds only setup statements
/// (`#import`, `#let`, `#set`, `#show`) and comments: it can't draw a page
/// of its own. The range is read at the depth it sits at: a block inside a
/// content block (`#box[..]`) is read among that block's children.
fn only_setup(source: &Source, (start, end): (usize, usize)) -> bool {
    if start >= end {
        return true;
    }
    // The innermost node holding the whole range (and more than it).
    let mut parent = LinkedNode::new(source.root());
    while let Some(child) = parent
        .children()
        .find(|c| c.range().start <= start && c.range().end >= end && c.range() != (start..end))
    {
        parent = child;
    }
    let nodes: Vec<LinkedNode> = parent
        .children()
        .filter(|node| node.range().start >= start && node.range().end <= end)
        .collect();
    if nodes.is_empty() {
        return source.text().get(start..end).is_some_and(|text| text.trim().is_empty());
    }
    let mut i = 0;
    while let Some(node) = nodes.get(i) {
        match node.kind() {
            SyntaxKind::Space | SyntaxKind::Parbreak | SyntaxKind::LineComment | SyntaxKind::BlockComment | SyntaxKind::Semicolon => i += 1,
            SyntaxKind::Hash => match nodes.get(i + 1).map(|n| n.kind()) {
                Some(SyntaxKind::ShowRule | SyntaxKind::SetRule | SyntaxKind::LetBinding | SyntaxKind::ModuleImport) => i += 2,
                _ => return false,
            },
            _ => return false,
        }
    }
    true
}

/// Where the document's setup ends: the byte offset after the last
/// `#show:` everything-rule among the statements at its top (imports,
/// `#let`, `#set`, `#show`, comments), or 0. What a template draws from there
/// (the title in its `.with(..)`, a `#let info = (..)`) lands on its cover
/// page, so it isn't the block before the cover.
fn setup_end(source: &Source) -> usize {
    let nodes: Vec<LinkedNode> = LinkedNode::new(source.root()).children().collect();
    let mut end = 0;
    let mut i = 0;
    while let Some(node) = nodes.get(i) {
        match node.kind() {
            SyntaxKind::Space | SyntaxKind::Parbreak | SyntaxKind::LineComment | SyntaxKind::BlockComment => i += 1,
            SyntaxKind::Hash => {
                let Some(expr) = nodes.get(i + 1) else { break };
                match expr.kind() {
                    SyntaxKind::ShowRule => {
                        if expr.cast::<ast::ShowRule>().is_some_and(|show| show.selector().is_none()) {
                            end = expr.range().end;
                        }
                    }
                    SyntaxKind::ModuleImport | SyntaxKind::LetBinding | SyntaxKind::SetRule => {}
                    _ => break,
                }
                i += 2;
                if nodes.get(i).is_some_and(|n| n.kind() == SyntaxKind::Semicolon) {
                    i += 1;
                }
            }
            _ => break,
        }
    }
    end
}

/// The pages a block that drew nothing of its own may have filled, from
/// [`foreign_pages`].
struct Foreign {
    /// The pages, in order.
    pages: Vec<usize>,
    /// Where the source drawn before the block ends (or [`setup_end`]).
    before: usize,
    /// Where the source drawn after the block starts (or the source's end).
    after: usize,
}

/// The whole pages a block that drew nothing of its own filled (a template's
/// `#cover-page(..)` or `#title-slide(..)`): the pages after the one with the
/// block before it and before the one with the block after it, where
/// something was drawn but nothing from this block or a later one. Earlier
/// source on them is allowed: a running header repeats the title. Source
/// before `setup` (see [`setup_end`]) doesn't count as the block before.
/// For `#include`s, only pages with something drawn from another file of the
/// project count, so a title page the template draws isn't the chapter's.
fn foreign_pages(pages: &[PageItems], source: &Source, setup: usize, (start, end): (usize, usize), includes: bool) -> Foreign {
    let own = || {
        pages
            .iter()
            .enumerate()
            .flat_map(|(index, page)| page.drawn.iter().filter_map(move |d| d.range.clone().map(|r| (index, r))))
    };
    let prev = own()
        .filter(|(_, r)| r.end <= start && r.start >= setup)
        .max_by(|a, b| a.1.end.cmp(&b.1.end).then(a.0.cmp(&b.0)));
    let next = own().filter(|(_, r)| r.start >= end).min_by(|a, b| a.1.start.cmp(&b.1.start).then(a.0.cmp(&b.0)));
    let from = prev.as_ref().map_or(0, |(page, _)| page + 1);
    let to = next.as_ref().map_or(pages.len(), |(page, _)| *page);
    let filled = (from..to)
        .filter(|&index| {
            let page = &pages[index];
            !page.drawn.is_empty()
                && page.drawn.iter().all(|d| d.range.as_ref().is_none_or(|r| r.end <= start))
                && (!includes || page.drawn.iter().any(|d| d.project))
        })
        .collect();
    Foreign {
        pages: filled,
        before: prev.map_or(setup.min(start), |(_, r)| r.end),
        after: next.map_or(source.text().len(), |(_, r)| r.start),
    }
}

/// Drops a rectangle that the next page repeats (a slide's block shown again
/// on each of its subslides), keeping the last, complete one: the same place
/// and the same text of the range `start..end`. A block that goes on to the
/// next page has the same place when it fills both, but other text.
fn without_repeats(rects: &mut Vec<PageRect>, pages: &[PageItems], start: usize, end: usize) {
    let text = |page: usize| -> String {
        pages[page]
            .drawn
            .iter()
            .filter(|d| d.range.as_ref().is_some_and(|r| r.start >= start && r.end <= end))
            .filter_map(|d| d.text.as_ref().map(|t| t.text.as_str()))
            .collect()
    };
    let same = |a: &PageRect, b: &PageRect| {
        b.page == a.page + 1
            && (a.x - b.x).abs() < 0.5
            && (a.y - b.y).abs() < 0.5
            && (a.width - b.width).abs() < 0.5
            && (a.height - b.height).abs() < 0.5
            && !a.whole
            && text(a.page) == text(b.page)
    };
    let repeated: Vec<bool> = (0..rects.len()).map(|i| rects.get(i + 1).is_some_and(|next| same(&rects[i], next))).collect();
    let mut flags = repeated.into_iter();
    rects.retain(|_| !flags.next().unwrap_or(false));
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
                return anchor.map_or_default(|a| linked_text(&drawn[a.page], &links[a.page], a));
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
