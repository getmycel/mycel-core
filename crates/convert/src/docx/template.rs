//! A `.docx`'s look as a Typst template (`template.typ`): page setup from
//! its last section, text and paragraph spacing from the default paragraph
//! style, heading and caption styles, and heading numbering. Earlier
//! sections that differ (a cover page with its own margins, pages without
//! numbers) become `#set page(..)` in the document where they start.
//!
//! Word's measures map onto Typst's only roughly: line spacing is set with
//! the text's ascender and descender as line edges, so that a line is about
//! as tall as Word's single line.

use std::collections::{HashMap, HashSet};

use super::tables::CellMargins;
use crate::xml::Element;

/// Twips per point and per centimetre.
const TWIPS_PER_PT: f64 = 20.0;
const TWIPS_PER_CM: f64 = 1440.0 / 2.54;
/// Word's single line spacing, in `w:spacing w:line` units (240ths).
const SINGLE_LINE: f64 = 240.0;
/// A line's height in text sizes, ascender to descender, for most fonts.
const LINE_EM: f64 = 1.2;

/// A font's ascent and descent as Word lays out a single line, in text
/// sizes: `usWinAscent` (with `hhea.lineGap`) and `usWinDescent` over
/// `unitsPerEm`, read from the fonts (and their metric-compatible twins).
/// Typst's `"ascender"` edge is the typographic ascender, which can be a
/// fifth of a line shorter; the template sets these instead.
fn word_metrics(font: &str) -> Option<(f64, f64)> {
    const UNITS: f64 = 2048.0;
    let (ascent, descent) = match font.to_lowercase().as_str() {
        "trebuchet ms" => (1923.0, 455.0),
        "calibri" | "carlito" => (1950.0, 550.0),
        "arial" | "liberation sans" | "arimo" => (1854.0 + 67.0, 434.0),
        "times new roman" | "liberation serif" | "tinos" => (1825.0 + 87.0, 443.0),
        _ => return None,
    };
    Some((ascent / UNITS, descent / UNITS))
}

/// The styles part, resolved through `basedOn`, with the theme's fonts and
/// the font table's families.
#[derive(Debug, Default)]
pub(crate) struct Sheet<'a> {
    /// Style id → its `w:style` element.
    styles: HashMap<&'a str, &'a Element>,
    /// Lowercased style name → id.
    names: HashMap<String, &'a str>,
    /// The default paragraph style's id (`Normal`).
    normal: Option<&'a str>,
    /// `w:docDefaults`' run and paragraph properties.
    run_defaults: Option<&'a Element>,
    para_defaults: Option<&'a Element>,
    /// The theme's heading (major) and body (minor) Latin fonts.
    major: Option<String>,
    minor: Option<String>,
    /// Font name → its family in the font table (`swiss`, `roman`, …).
    families: HashMap<String, String>,
    /// The default paragraph style font's ascent and descent in Word, in
    /// text sizes, when [`word_metrics`] knows it.
    metrics: Option<(f64, f64)>,
    /// The language most of the text's runs set (`en-GB`), once read.
    pub(crate) text_language: Option<String>,
    /// Whether Word hyphenates the document (`w:autoHyphenation`).
    pub(crate) hyphenate: bool,
    /// The distance between default tab stops in twips, once a tab in the
    /// middle of a line needs the template's `tab` function.
    pub(crate) tabs: Option<u64>,
    /// Whether the document has footnotes (their text takes Word's
    /// "footnote text" size).
    pub(crate) footnotes: bool,
}

impl<'a> Sheet<'a> {
    /// Reads the styles part with the theme (`word/theme/theme1.xml`) and
    /// font table (`word/fontTable.xml`), each optional.
    pub(crate) fn new(styles: Option<&'a Element>, theme: Option<&Element>, fonts: Option<&Element>) -> Self {
        let mut sheet = Sheet::default();
        if let Some(root) = styles {
            for style in root.elements().filter(|e| e.name == "style") {
                let Some(id) = style.attr("styleId") else { continue };
                sheet.styles.insert(id, style);
                if let Some(name) = style.child("name").and_then(|n| n.attr("val")) {
                    sheet.names.insert(name.to_lowercase(), id);
                }
                if style.attr("type") == Some("paragraph") && style.attr("default") == Some("1") {
                    sheet.normal = Some(id);
                }
            }
            let defaults = root.child("docDefaults");
            sheet.run_defaults = defaults.and_then(|d| d.child("rPrDefault")?.child("rPr"));
            sheet.para_defaults = defaults.and_then(|d| d.child("pPrDefault")?.child("pPr"));
        }
        if let Some(fonts) = theme.and_then(|t| t.find("fontScheme")) {
            let latin = |scheme: &str| fonts.child(scheme)?.child("latin")?.attr("typeface").map(String::from);
            sheet.major = latin("majorFont").filter(|f| !f.is_empty());
            sheet.minor = latin("minorFont").filter(|f| !f.is_empty());
        }
        for font in fonts.into_iter().flat_map(Element::elements).filter(|e| e.name == "font") {
            if let (Some(name), Some(family)) = (font.attr("name"), font.child("family").and_then(|f| f.attr("val"))) {
                sheet.families.insert(name.to_string(), family.to_string());
            }
        }
        sheet.metrics = sheet.text(sheet.normal).font.as_deref().and_then(word_metrics);
        sheet
    }

    /// A single line's height in text sizes, as Word lays the default
    /// paragraph style's font out.
    fn line_em(&self) -> f64 {
        self.metrics.map_or(LINE_EM, |(ascent, descent)| ascent + descent)
    }

    /// Each paragraph style's lines, by style id (`""` for a paragraph
    /// without a style).
    pub(crate) fn lines(&self) -> HashMap<String, Lines> {
        let mut out: HashMap<String, Lines> = self
            .styles
            .iter()
            .filter(|(_, style)| style.attr("type") == Some("paragraph"))
            .map(|(id, _)| ((*id).to_string(), self.style_lines(Some(id))))
            .collect();
        out.insert(String::new(), self.style_lines(self.normal));
        out
    }

    /// Each paragraph style's left indent in twips, by style id (`""` for
    /// a paragraph without a style).
    pub(crate) fn indents(&self) -> HashMap<String, i32> {
        let mut out: HashMap<String, i32> = self
            .styles
            .iter()
            .filter(|(_, style)| style.attr("type") == Some("paragraph"))
            .map(|(id, _)| ((*id).to_string(), self.indent(Some(id))))
            .collect();
        out.insert(String::new(), self.indent(self.normal));
        out
    }

    /// Each paragraph style's tab stops (`""` for the default style), set
    /// along its chain from the base down.
    pub(crate) fn tab_stops(&self) -> HashMap<String, Vec<Stop>> {
        let stops = |id: Option<&str>| {
            let mut stops = Vec::new();
            for style in self.chain(id).into_iter().rev() {
                apply_tabs(&mut stops, style.child("pPr").and_then(|p| p.child("tabs")));
            }
            stops
        };
        let mut out: HashMap<String, Vec<Stop>> = self
            .styles
            .iter()
            .filter(|(_, style)| style.attr("type") == Some("paragraph"))
            .map(|(id, _)| ((*id).to_string(), stops(Some(id))))
            .collect();
        out.insert(String::new(), stops(self.normal));
        out
    }

    /// Each table style's cell margins (`""` for the default table style),
    /// set along its chain from the base down.
    pub(crate) fn table_margins(&self) -> HashMap<String, CellMargins> {
        let margins = |id: &str| {
            self.chain(Some(id)).into_iter().fold(CellMargins::default(), |margins, style| {
                margins.or(CellMargins::read(style.child("tblPr").and_then(|p| p.child("tblCellMar"))))
            })
        };
        let tables = self.styles.iter().filter(|(_, style)| style.attr("type") == Some("table"));
        let mut out: HashMap<String, CellMargins> = tables.clone().map(|(id, _)| ((*id).to_string(), margins(id))).collect();
        if let Some((id, _)) = tables.into_iter().find(|(_, style)| style.attr("default") == Some("1")) {
            out.insert(String::new(), margins(id));
        }
        out
    }

    /// A paragraph style's left indent in twips.
    fn indent(&self, id: Option<&str>) -> i32 {
        self.property(id, "pPr", "ind").and_then(left_indent).unwrap_or(0)
    }

    fn style_lines(&self, id: Option<&str>) -> Lines {
        let spacing = self.spacing(id);
        let size = self.text(id).size;
        let line = match spacing.line {
            Line::Multiple(m) => m * self.line_em() * size,
            Line::Exact(pt) => pt,
        };
        Lines { size, line, before: spacing.before, after: spacing.after, em: self.line_em() }
    }

    /// The id of the style named `name` (lowercase, as Word names them).
    pub(crate) fn id(&self, name: &str) -> Option<&'a str> {
        self.names.get(name).copied()
    }

    /// The style and the ones it's based on, nearest first.
    fn chain(&self, id: Option<&str>) -> Vec<&'a Element> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut at = id;
        while let Some(current) = at.filter(|c| seen.insert(c.to_string())) {
            let Some(style) = self.styles.get(current) else { break };
            out.push(*style);
            at = style.child("basedOn").and_then(|b| b.attr("val"));
        }
        out
    }

    /// The first `property` (a child of `rPr` or `pPr`, per `part`) along the
    /// style's chain, then in the document defaults.
    fn property(&self, id: Option<&str>, part: &str, property: &str) -> Option<&'a Element> {
        let defaults = if part == "rPr" { self.run_defaults } else { self.para_defaults };
        self.chain(id)
            .into_iter()
            .filter_map(|style| style.child(part))
            .chain(defaults)
            .find_map(|props| props.child(property))
    }

    /// The first value of `attr` on `property` along the chain: Word sets a
    /// property's attributes on different styles (`before` on the heading,
    /// `line` on Normal).
    fn value(&self, id: Option<&str>, part: &str, property: &str, attr: &str) -> Option<&'a str> {
        let defaults = if part == "rPr" { self.run_defaults } else { self.para_defaults };
        self.chain(id)
            .into_iter()
            .filter_map(|style| style.child(part))
            .chain(defaults)
            .find_map(|props| props.child(property)?.attr(attr))
    }

    /// Whether a toggle property (`b`, `i`) is on.
    fn toggle(&self, id: Option<&str>, property: &str) -> bool {
        self.property(id, "rPr", property)
            .is_some_and(|el| el.attr("val").is_none_or(|v| !matches!(v, "0" | "false" | "off")))
    }

    /// The text look of a style.
    fn text(&self, id: Option<&str>) -> Text {
        let font = self.chain(id).into_iter().filter_map(|s| s.child("rPr")?.child("rFonts")).chain(
            self.run_defaults.and_then(|r| r.child("rFonts")),
        );
        let font = font.into_iter().find_map(|fonts| match fonts.attr("asciiTheme") {
            Some(theme) if theme.starts_with("major") => self.major.clone(),
            Some(_) => self.minor.clone(),
            None => fonts.attr("ascii").map(String::from),
        });
        let size = self.value(id, "rPr", "sz", "val").and_then(|v| v.parse::<f64>().ok()).map_or(10.0, |half| half / 2.0);
        let color = self
            .value(id, "rPr", "color", "val")
            .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()) && *c != "000000")
            .map(str::to_ascii_lowercase);
        Text { font, size, bold: self.toggle(id, "b"), italic: self.toggle(id, "i"), color }
    }

    /// A paragraph style's spacing: before, after (points) and line
    /// spacing.
    fn spacing(&self, id: Option<&str>) -> Spacing {
        let pt = |attr: &str| {
            self.value(id, "pPr", "spacing", attr).and_then(|v| v.parse::<f64>().ok()).map_or(0.0, |t| t / TWIPS_PER_PT)
        };
        let line = self.value(id, "pPr", "spacing", "line").and_then(|v| v.parse::<f64>().ok());
        let line = match (line, self.value(id, "pPr", "spacing", "lineRule")) {
            (Some(line), None | Some("auto")) => Line::Multiple(line / SINGLE_LINE),
            (Some(line), Some(_)) => Line::Exact(line / TWIPS_PER_PT),
            (None, _) => Line::Multiple(1.0),
        };
        Spacing { before: pt("before"), after: pt("after"), line }
    }

    /// A font list for `font`: it, then a font Mycel serves that looks like
    /// it (Word's fonts aren't free to bundle).
    fn fonts(&self, font: &str) -> String {
        let fallback = match font.to_lowercase().as_str() {
            "times new roman" | "times" | "liberation serif" | "tinos" => "TeX Gyre Termes",
            "arial" | "helvetica" | "liberation sans" | "arimo" => "TeX Gyre Heros",
            "courier new" | "courier" | "liberation mono" | "cousine" => "TeX Gyre Cursor",
            "palatino linotype" | "book antiqua" | "palatino" => "TeX Gyre Pagella",
            "century schoolbook" => "TeX Gyre Schola",
            "bookman old style" => "TeX Gyre Bonum",
            "century gothic" => "TeX Gyre Adventor",
            _ => match self.families.get(font).map(String::as_str) {
                Some("roman") => "Libertinus Serif",
                Some("modern") => "DejaVu Sans Mono",
                _ => "Inter",
            },
        };
        if font.eq_ignore_ascii_case(fallback) {
            typst_str(font)
        } else {
            format!("({}, {})", typst_str(font), typst_str(fallback))
        }
    }

    /// A style's alignment as Typst (`start`, `center`, …); `None` for left.
    fn align(&self, id: Option<&str>) -> Option<&'static str> {
        match self.value(id, "pPr", "jc", "val")? {
            "center" => Some("center"),
            "right" | "end" => Some("end"),
            _ => None,
        }
    }

    /// The text's language: the one most of its runs are in, else the
    /// default paragraph style's.
    fn language(&self) -> Option<(String, Option<String>)> {
        let lang = self.text_language.as_deref().or_else(|| self.value(self.normal, "rPr", "lang", "val"))?;
        let (lang, region) = lang.split_once('-').map_or((lang, None), |(l, r)| (l, Some(r)));
        let valid = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_alphabetic());
        valid(lang, 2).then(|| (lang.to_lowercase(), region.filter(|r| valid(r, 2)).map(str::to_uppercase)))
    }
}

/// A run style's look.
#[derive(Debug)]
struct Text {
    font: Option<String>,
    /// Points.
    size: f64,
    bold: bool,
    italic: bool,
    /// Hex, lowercase, without `#`.
    color: Option<String>,
}

/// A paragraph style's lines in Word, in points: its text size, line
/// pitch, and the space before and after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lines {
    size: f64,
    line: f64,
    before: f64,
    after: f64,
    /// A single line's height in text sizes (`Sheet::line_em`).
    em: f64,
}

impl Default for Lines {
    /// Word's defaults: a single line of 10-point text, no spacing.
    fn default() -> Self {
        Lines { size: 10.0, line: 10.0 * LINE_EM, before: 0.0, after: 0.0, em: LINE_EM }
    }
}

impl Lines {
    /// These lines with what a paragraph's own `w:spacing` sets.
    pub(crate) fn with(mut self, spacing: Option<&Element>) -> Self {
        let Some(spacing) = spacing else { return self };
        let number = |attr: &str| spacing.attr(attr)?.parse::<f64>().ok();
        self.before = number("before").map_or(self.before, |t| t / TWIPS_PER_PT);
        self.after = number("after").map_or(self.after, |t| t / TWIPS_PER_PT);
        if let Some(line) = number("line") {
            self.line = match spacing.attr("lineRule") {
                None | Some("auto") => line / SINGLE_LINE * self.em * self.size,
                Some(_) => line / TWIPS_PER_PT,
            };
        }
        self
    }

    /// An empty paragraph's height: a run of them is how a cover page
    /// spaces its lines out.
    pub(crate) fn height(self) -> f64 {
        self.line + self.before + self.after
    }

    /// The gap between lines, as in the template's `par.leading`.
    pub(crate) fn leading(self) -> f64 {
        (self.line - self.em * self.size).max(0.0)
    }

    /// The gap between two such paragraphs, as in `par.spacing`.
    pub(crate) fn spacing(self) -> f64 {
        self.before + self.after + self.leading()
    }

    /// The space before such a paragraph, in points.
    pub(crate) fn before(self) -> f64 {
        self.before
    }

    /// The space after such a paragraph, in points.
    pub(crate) fn after(self) -> f64 {
        self.after
    }

    /// The text size, in points.
    pub(crate) fn size(self) -> f64 {
        self.size
    }

    /// A single line's height in text sizes.
    pub(crate) fn em(self) -> f64 {
        self.em
    }
}

#[derive(Debug)]
struct Spacing {
    /// Points.
    before: f64,
    after: f64,
    line: Line,
}

#[derive(Debug, Clone, Copy)]
enum Line {
    /// Times the single line spacing.
    Multiple(f64),
    /// Points from baseline to baseline (`exact`, `atLeast`).
    Exact(f64),
}

impl Line {
    /// The gap between lines, for `par.leading`.
    fn leading(self, line_em: f64) -> String {
        match self {
            Line::Multiple(m) => em(((m - 1.0) * line_em).max(0.0)),
            Line::Exact(pt) => format!("{} - {}", points(pt), em(line_em)),
        }
    }

    /// `pt` points plus the leading, for a gap between paragraphs.
    fn with_leading(self, pt: f64, line_em: f64) -> String {
        match self {
            Line::Multiple(m) if m > 1.0 => format!("{} + {}", points(pt), self.leading(line_em)),
            Line::Exact(_) => format!("{} + {}", points(pt), self.leading(line_em)),
            Line::Multiple(_) => points(pt),
        }
    }
}

/// A section's page: size, margins and its page number.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    /// Width and height in twips.
    size: (u64, u64),
    /// Top, right, bottom, left, in twips.
    margin: [u64; 4],
    /// Distance from the page edge to the header and the footer, in twips.
    header: u64,
    footer: u64,
    number: Option<PageNumber>,
    /// Pictures in the header and the footer.
    header_images: Vec<MarginImage>,
    footer_images: Vec<MarginImage>,
    /// The header's and the footer's text lines, as Typst (`margin_lines`).
    header_lines: Vec<String>,
    footer_lines: Vec<String>,
    /// The section's page numbers restart at this number.
    start: Option<u64>,
    /// A continuous section break: the page goes on (Typst can't change the
    /// page there).
    continuous: bool,
}

/// Where a section shows its page number, and in what numbering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageNumber {
    top: bool,
    align: &'static str,
    format: &'static str,
}

/// What a header or footer part holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Margin {
    /// Where its page number (a `PAGE` field) sits.
    pub(crate) number: Option<&'static str>,
    /// Whether it holds text beyond the page number (left out).
    pub(crate) text: bool,
    /// Its pictures (a logo, a coloured bar), in order.
    pub(crate) images: Vec<MarginImage>,
    /// How tall its paragraphs are, in twips: a header that reaches past
    /// the top margin pushes the text down in Word (a footer, up).
    pub(crate) height: u64,
    /// Its text lines laid out as Word does (`margin_lines`), once read.
    pub(crate) lines: Vec<String>,
}

/// A picture in a header or footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarginImage {
    /// The relationship id until the part's relationships are read, then
    /// the picture's path in the document (`media/image1.png`).
    pub(crate) src: String,
    /// Width in EMUs.
    pub(crate) width: u64,
    /// `left`, `center` or `right`: its paragraph's alignment.
    pub(crate) align: &'static str,
}

impl Page {
    /// Reads a `w:sectPr`, with its section's header and footer, already
    /// resolved (inherited from the section before when it has none).
    pub(crate) fn read(sect: &Element, header: &Margin, footer: &Margin) -> Self {
        let twips = |el: Option<&Element>, attr: &str, default: u64| {
            el.and_then(|e| e.attr(attr)?.parse::<i64>().ok()).map_or(default, i64::unsigned_abs)
        };
        let size = sect.child("pgSz");
        let margin = sect.child("pgMar");
        let numbers = sect.child("pgNumType");
        let format = match numbers.and_then(|n| n.attr("fmt")) {
            Some("lowerRoman") => "i",
            Some("upperRoman") => "I",
            Some("lowerLetter") => "a",
            Some("upperLetter") => "A",
            _ => "1",
        };
        let number = match (header.number, footer.number) {
            (Some(align), _) => Some(PageNumber { top: true, align, format }),
            (None, Some(align)) => Some(PageNumber { top: false, align, format }),
            (None, None) => None,
        };
        let (header_at, footer_at) = (twips(margin, "header", 720), twips(margin, "footer", 720));
        // The text starts below the header when the header reaches past the
        // top margin, and ends above the footer likewise; a negative margin
        // is exact and doesn't move.
        let reach = |attr: &str, at: u64, part: &Margin| {
            let given = twips(margin, attr, 1_440);
            let exact = margin.and_then(|m| m.attr(attr)).is_some_and(|v| v.starts_with('-'));
            if exact || part.height == 0 { given } else { given.max(at + part.height) }
        };
        Page {
            size: (twips(size, "w", 11_906), twips(size, "h", 16_838)),
            margin: [
                reach("top", header_at, header),
                twips(margin, "right", 1_440),
                reach("bottom", footer_at, footer),
                twips(margin, "left", 1_440),
            ],
            header: header_at,
            footer: footer_at,
            number,
            header_images: header.images.clone(),
            footer_images: footer.images.clone(),
            header_lines: header.lines.clone(),
            footer_lines: footer.lines.clone(),
            start: numbers.and_then(|n| n.attr("start")?.parse().ok()),
            continuous: sect.child("type").and_then(|t| t.attr("val")) == Some("continuous"),
        }
    }

    /// All of this page's `set page` arguments.
    fn args(&self) -> Vec<String> {
        let mut args = self.size_args();
        args.push(self.margin_arg());
        args.extend(self.marginal_args(None));
        args
    }

    fn size_args(&self) -> Vec<String> {
        let (w, h) = self.size;
        let (short, long) = (w.min(h), w.max(h));
        // Within a millimetre or so of a known size.
        let near = |a: u64, b: u64| a.abs_diff(b) <= 60;
        let paper = [("a4", 11_906, 16_838), ("us-letter", 12_240, 15_840), ("a5", 8_391, 11_906), ("us-legal", 12_240, 20_160)]
            .into_iter()
            .find(|(_, pw, ph)| near(short, *pw) && near(long, *ph));
        match paper {
            Some((name, _, _)) if w > h => vec![format!("paper: {}", typst_str(name)), "flipped: true".into()],
            Some((name, _, _)) => vec![format!("paper: {}", typst_str(name))],
            None => vec![format!("width: {}", cm(w)), format!("height: {}", cm(h))],
        }
    }

    fn margin_arg(&self) -> String {
        let [top, right, bottom, left] = self.margin;
        format!("margin: (top: {}, right: {}, bottom: {}, left: {})", cm(top), cm(right), cm(bottom), cm(left))
    }

    /// The page numbering and the header and footer. A margin with
    /// pictures becomes the header (or footer) itself, placed at Word's
    /// distance from the page edge; one with only a page number keeps
    /// Typst's numbering, moved to the same place. `previous` is the page
    /// this one follows (`None` in the template), to undo its pictures.
    fn marginal_args(&self, previous: Option<&Page>) -> Vec<String> {
        let mut args = vec![match &self.number {
            Some(number) => format!("numbering: {}", typst_str(number.format)),
            None => "numbering: none".into(),
        }];
        for top in [true, false] {
            let (name, gap_name, images, lines, distance, margin) = if top {
                ("header", "header-ascent", &self.header_images, &self.header_lines, self.header, self.margin[0])
            } else {
                ("footer", "footer-descent", &self.footer_images, &self.footer_lines, self.footer, self.margin[2])
            };
            // The page before had a header (or footer) of its own to undo.
            let had = previous.is_some_and(|p| {
                let (images, lines) = if top { (&p.header_images, &p.header_lines) } else { (&p.footer_images, &p.footer_lines) };
                !images.is_empty() || !lines.is_empty()
            });
            let number = self.number.as_ref().filter(|n| n.top == top);
            if !images.is_empty() || !lines.is_empty() {
                args.push(format!("{name}: {}", marginal(images, lines, number, top, distance)));
                args.push(format!("{gap_name}: 0%"));
                continue;
            }
            if had {
                args.push(format!("{name}: auto"));
            }
            if let Some(number) = number {
                let vertical = if top { "top" } else { "bottom" };
                args.push(format!("number-align: {vertical} + {}", number.align));
                // Where Word puts the header or footer: its distance from the edge.
                let gap = margin.saturating_sub(distance);
                args.push(format!("{gap_name}: {} - {}", cm(gap), em(LINE_EM)));
            } else if had {
                args.push(format!("{gap_name}: 30%"));
            }
        }
        args
    }

    /// Typst for where this section starts after `previous`: the page
    /// arguments that changed (or a page break), and a restarted page
    /// count. `None` for a continuous break.
    pub(crate) fn change_from(&self, previous: &Page) -> Option<String> {
        if self.continuous {
            return None;
        }
        let args = self.changed_args(previous);
        // A section starts on a new page; changing the page does that too.
        let mut out = vec![if args.is_empty() {
            "#pagebreak(weak: true)".to_string()
        } else {
            format!("#set page({})", args.join(", "))
        }];
        if let Some(start) = self.start {
            out.push(format!("#counter(page).update({start})"));
        }
        Some(out.join("\n"))
    }

    /// The `set page` arguments that differ from `previous`.
    pub(crate) fn changed_args(&self, previous: &Page) -> Vec<String> {
        let mut args = Vec::new();
        if self.size != previous.size {
            args.extend(self.size_args());
        }
        if self.margin != previous.margin {
            args.push(self.margin_arg());
        }
        let images = !self.header_images.is_empty() || !self.footer_images.is_empty() || !self.header_lines.is_empty() || !self.footer_lines.is_empty();
        let placed = (self.margin, self.header, self.footer) != (previous.margin, previous.header, previous.footer);
        if self.number != previous.number
            || self.header_images != previous.header_images
            || self.footer_images != previous.footer_images
            || self.header_lines != previous.header_lines
            || self.footer_lines != previous.footer_lines
            || ((self.number.is_some() || images) && placed)
        {
            args.extend(self.marginal_args(Some(previous)));
        }
        args
    }
}

/// A header (`top`) or footer, `distance` twips from the page edge: its
/// text `lines` with its pictures over them (as Word floats a logo over
/// the header's text); without text, its pictures and the page number.
fn marginal(images: &[MarginImage], lines: &[String], number: Option<&PageNumber>, top: bool, distance: u64) -> String {
    let image = |image: &MarginImage| format!("image({}, width: {})", typst_str(&image.src), cm(image.width / EMU_PER_TWIP));
    let body = if lines.is_empty() {
        let mut items: Vec<String> = images.iter().map(|i| format!("align({}, {})", i.align, image(i))).collect();
        if let Some(number) = number {
            items.push(format!("align({}, context counter(page).display())", number.align));
        }
        if items.len() == 1 { items.remove(0) } else { format!("stack({})", items.join(", ")) }
    } else {
        let placed = images.iter().map(|i| format!("place(top + {}, {})", i.align, image(i)));
        let mut items: Vec<String> = placed.collect();
        items.push(format!("stack({})", lines.join(", ")));
        format!("{{ {} }}", items.join(" ; "))
    };
    let edge = if top { "top" } else { "bottom" };
    format!("align({edge}, pad({edge}: {}, {body}))", cm(distance))
}

/// EMUs (drawing sizes) per twip.
const EMU_PER_TWIP: u64 = 635;
/// EMUs per point.
const EMU_PER_PT: f64 = 12_700.0;

/// What a header or footer part holds: where its page number sits (from its
/// paragraph's alignment, or the tabs before the field: Word's header style
/// has a centre and a right tab stop), whether it has other text, and how
/// tall it is with each paragraph's style (`lines`, `""` the normal one).
pub(crate) fn margin_part(root: &Element, lines: &HashMap<String, Lines>) -> Margin {
    let mut out = Margin::default();
    // Its own paragraphs, not those in its tables or text boxes.
    let mut height = 0.0;
    for p in root.elements().filter(|e| e.name == "p") {
        let ppr = p.child("pPr");
        let style = ppr.and_then(|ppr| ppr.child("pStyle")?.attr("val")).unwrap_or_default();
        let line = lines.get(style).or_else(|| lines.get("")).copied().unwrap_or_default().with(ppr.and_then(|ppr| ppr.child("spacing")));
        // A picture in the line (not one floating over the page) makes it taller.
        let mut pictures = Vec::new();
        collect(p, "inline", &mut pictures);
        #[expect(clippy::cast_precision_loss, reason = "drawing sizes are far below 2^52 EMUs")]
        let picture = pictures
            .iter()
            .filter_map(|inline| inline.child("extent")?.attr("cy")?.parse::<u64>().ok())
            .map(|cy| cy as f64 / EMU_PER_PT)
            .fold(0.0, f64::max);
        height += line.height() - line.line + line.line.max(picture);
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a header's height in twips, rounded")]
    {
        out.height = (height * TWIPS_PER_PT).round().max(0.0) as u64;
    }
    let mut paragraphs = Vec::new();
    collect(root, "p", &mut paragraphs);
    for p in paragraphs {
        let mut tabs = 0;
        let mut aligned = None;
        let jc = p.child("pPr").and_then(|ppr| ppr.child("jc")?.attr("val"));
        let mut drawings = Vec::new();
        collect(p, "drawing", &mut drawings);
        for drawing in drawings {
            let Some(src) = drawing.find("blip").and_then(|b| b.attr("embed")) else { continue };
            let width = drawing.find("extent").and_then(|e| e.attr("cx")?.parse().ok()).unwrap_or(0);
            let align = match jc {
                Some("center") => "center",
                Some("right" | "end") => "right",
                _ => "left",
            };
            out.images.push(MarginImage { src: src.to_string(), width, align });
        }
        let mut texts = Vec::new();
        collect(p, "t", &mut texts);
        out.text |= texts.iter().any(|t| t.text().chars().any(|c| !c.is_ascii_digit() && !c.is_whitespace()));
        let mut items = Vec::new();
        collect_any(p, &["tab", "ptab", "instrText", "fldSimple"], &mut items);
        for item in items {
            match item.name.as_str() {
                "tab" if item.attr("val").is_none() => tabs += 1,
                "ptab" => aligned = item.attr("alignment").map(String::from),
                "instrText" | "fldSimple" => {
                    let instr = if item.name == "fldSimple" { item.attr("instr").unwrap_or_default().to_string() } else { item.text() };
                    if instr.split_whitespace().next() == Some("PAGE") && out.number.is_none() {
                        out.number = Some(match (aligned.as_deref(), jc, tabs) {
                            (Some("center"), _, _) | (None, Some("center"), _) | (None, None, 1) => "center",
                            (Some("right"), _, _) | (None, Some("right" | "end"), _) => "right",
                            (None, None, n) if n >= 2 => "right",
                            _ => "left",
                        });
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// A tab stop: where it is, in twips from the margin, and how the text
/// after the tab lines up with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stop {
    pub(crate) pos: i64,
    pub(crate) align: Align,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

/// `tabs`' stops set onto `stops`, and those it clears taken off.
pub(crate) fn apply_tabs(stops: &mut Vec<Stop>, tabs: Option<&Element>) {
    for tab in tabs.into_iter().flat_map(Element::elements).filter(|t| t.name == "tab") {
        let Some(pos) = tab.attr("pos").and_then(|p| p.parse::<i64>().ok()) else { continue };
        stops.retain(|stop| stop.pos != pos);
        let align = match tab.attr("val") {
            Some("clear") => continue,
            Some("center") => Align::Center,
            Some("right" | "end") => Align::Right,
            _ => Align::Left,
        };
        stops.push(Stop { pos, align });
    }
    stops.sort_by_key(|stop| stop.pos);
}

/// One piece of a header line: its text as Typst markup.
#[derive(Debug, Default)]
struct Segment {
    markup: String,
    /// How it lines up: at the tab stop it follows, or (a `w:ptab`) at the
    /// margin's centre or right.
    stop: Option<Stop>,
    ptab: Option<Align>,
}

/// The lines of a header or footer part with words in it, as Typst: each
/// paragraph a block as tall as Word's line, its pieces placed at the tab
/// stops before them (its style's, then its own). `PAGE` and `NUMPAGES`
/// fields count; other fields show their last result.
pub(crate) fn margin_lines(root: &Element, sheet: &Sheet<'_>, lines: &HashMap<String, Lines>) -> Vec<String> {
    root.elements()
        .filter(|e| e.name == "p")
        .map(|p| {
            let ppr = p.child("pPr");
            let style = ppr.and_then(|ppr| ppr.child("pStyle")?.attr("val"));
            let line = lines
                .get(style.unwrap_or_default())
                .or_else(|| lines.get(""))
                .copied()
                .unwrap_or_default()
                .with(ppr.and_then(|ppr| ppr.child("spacing")));
            let mut stops = Vec::new();
            for style in sheet.chain(style.or(sheet.normal)).into_iter().rev() {
                apply_tabs(&mut stops, style.child("pPr").and_then(|p| p.child("tabs")));
            }
            apply_tabs(&mut stops, ppr.and_then(|p| p.child("tabs")));
            let mut walk = LineWalk { stops, default_tab: 720, segments: vec![Segment::default()], at: 0, fields: Vec::new() };
            walk.runs(p, false);
            let placed: Vec<String> = walk.segments.iter().filter(|s| !s.markup.is_empty()).map(Segment::placed).collect();
            let size = sheet.text(style.or(sheet.normal)).size;
            format!("block(width: 100%, height: {}, text(size: {}, {{ {} }}))", points(line.height()), points(size), placed.join(" ; "))
        })
        .collect()
}

impl Segment {
    /// `place(..)` of this piece where its stop puts it.
    fn placed(&self) -> String {
        // A box wider than any page, ending (or centred) at the stop.
        const WIDE: f64 = 30.0;
        let content = format!("[{}]", self.markup);
        match (self.ptab, self.stop) {
            (Some(Align::Right), _) => format!("place(top + right, {content})"),
            (Some(Align::Center), _) => format!("place(top + center, {content})"),
            (_, Some(Stop { pos, align: Align::Right })) => {
                format!("place(dx: {} - {WIDE}cm, box(width: {WIDE}cm, align(right, {content})))", signed_cm(pos))
            }
            (_, Some(Stop { pos, align: Align::Center })) => {
                format!("place(dx: {} - {}cm, box(width: {WIDE}cm, align(center, {content})))", signed_cm(pos), WIDE / 2.0)
            }
            (_, Some(Stop { pos, align: Align::Left })) => format!("place(dx: {}, {content})", signed_cm(pos)),
            (_, None) => format!("place({content})"),
        }
    }
}

/// The template's `tab` function: a tab in the middle of a line, as Word
/// lays it out. Typst has no tab stops, so it measures where it stands and
/// fills the line up to the next stop past that (from the left margin),
/// else to the next default stop, `step` twips apart.
fn tab_function(step: u64) -> String {
    format!(
        "// A tab: the space up to the next of `stops` (from the left margin),\n\
         // else up to the next multiple of `step`, at most to the right margin.\n\
         #let tab(..stops, step: {}) = context {{\n  \
           let side(name) = {{\n    \
             let margin = page.margin\n    \
             let side = if type(margin) == dictionary {{ margin.at(name, default: margin.at(\"x\", default: margin.at(\"rest\", default: 2.5cm))) }} else if margin == auto {{ 2.5cm }} else {{ margin }}\n    \
             if type(side) == relative {{ side.length.to-absolute() + side.ratio * page.width }} else {{ side.to-absolute() }}\n  \
           }}\n  \
           let left = side(\"left\")\n  \
           let x = here().position().x - left\n  \
           let next = stops.pos().map(s => s.to-absolute()).find(s => s > x + 0.01pt)\n  \
           let step = step.to-absolute()\n  \
           let to = if next == none {{ (calc.floor(x / step) + 1) * step }} else {{ next }}\n  \
           h(calc.max(0pt, calc.min(to, page.width - left - side(\"right\")) - x))\n\
         }}\n\n",
        cm(step.max(1))
    )
}

pub(crate) fn signed_cm(twips: i64) -> String {
    let cm = cm(twips.unsigned_abs());
    if twips < 0 { format!("-{cm}") } else { cm }
}

/// Walks a header paragraph's runs into its pieces.
struct LineWalk {
    stops: Vec<Stop>,
    default_tab: i64,
    segments: Vec<Segment>,
    /// Where the current piece starts, in twips.
    at: i64,
    /// Fields open (instruction, past `separate`), innermost last.
    fields: Vec<(String, bool)>,
}

impl LineWalk {
    fn current(&mut self) -> &mut Segment {
        if self.segments.is_empty() {
            self.segments.push(Segment::default());
        }
        let last = self.segments.len() - 1;
        &mut self.segments[last]
    }

    /// A tab: the next piece starts at the next stop past this one's start.
    fn tab(&mut self) {
        let stop = self.stops.iter().copied().find(|s| s.pos > self.at).unwrap_or_else(|| {
            let step = self.default_tab.max(1);
            Stop { pos: (self.at / step + 1) * step, align: Align::Left }
        });
        self.at = stop.pos;
        self.segments.push(Segment { stop: Some(stop), ..Segment::default() });
    }

    /// Whether text here is a counted field's stale result.
    fn hidden(&self) -> bool {
        self.fields.iter().any(|(instr, result)| *result && counted_field(instr).is_some())
    }

    fn field(&mut self, instr: &str) {
        if let Some(markup) = counted_field(instr) {
            self.current().markup.push_str(markup);
        }
    }

    fn runs(&mut self, el: &Element, bold: bool) {
        for child in el.elements() {
            match child.name.as_str() {
                "r" => self.run(child, bold),
                "fldSimple" => {
                    let instr = child.attr("instr").unwrap_or_default().to_string();
                    self.field(&instr);
                    self.fields.push((instr, true));
                    self.runs(child, bold);
                    self.fields.pop();
                }
                "hyperlink" | "ins" | "smartTag" | "customXml" | "sdt" | "sdtContent" => self.runs(child, bold),
                _ => {}
            }
        }
    }

    fn run(&mut self, r: &Element, outer_bold: bool) {
        let bold = r
            .child("rPr")
            .and_then(|p| p.child("b"))
            .map_or(outer_bold, |b| b.attr("val").is_none_or(|v| !matches!(v, "0" | "false" | "off")));
        for child in r.elements() {
            match child.name.as_str() {
                "fldChar" => match child.attr("fldCharType") {
                    Some("begin") => self.fields.push((String::new(), false)),
                    Some("separate") => {
                        if let Some((instr, result)) = self.fields.last_mut() {
                            *result = true;
                            let instr = instr.clone();
                            self.field(&instr);
                        }
                    }
                    Some("end") => {
                        if let Some((instr, false)) = self.fields.pop() {
                            self.field(&instr);
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some((instr, false)) = self.fields.last_mut() {
                        instr.push_str(&child.text());
                    }
                }
                _ if self.hidden() => {}
                "t" => {
                    let text = child.text();
                    let markup = if bold { format!("#strong({})", typst_str(&text)) } else { format!("#{}", typst_str(&text)) };
                    self.current().markup.push_str(&markup);
                }
                "tab" => self.tab(),
                "ptab" => {
                    let align = match child.attr("alignment") {
                        Some("center") => Align::Center,
                        Some("right") => Align::Right,
                        _ => Align::Left,
                    };
                    self.segments.push(Segment { ptab: Some(align), ..Segment::default() });
                }
                _ => {}
            }
        }
    }
}

/// The Typst a field that counts pages stands for.
fn counted_field(instr: &str) -> Option<&'static str> {
    match instr.split_whitespace().next()? {
        "PAGE" => Some("#context counter(page).display()"),
        "NUMPAGES" | "SECTIONPAGES" => Some("#context counter(page).final().first()"),
        _ => None,
    }
}

/// Every descendant of `el` named `name`, in document order.
pub(crate) fn collect<'e>(el: &'e Element, name: &str, out: &mut Vec<&'e Element>) {
    collect_any(el, &[name], out);
}

fn collect_any<'e>(el: &'e Element, names: &[&str], out: &mut Vec<&'e Element>) {
    for child in el.elements() {
        if names.contains(&child.name.as_str()) {
            out.push(child);
        } else {
            collect_any(child, names, out);
        }
    }
}

/// The Typst numbering pattern of Word's heading list (`%1.%2` → `1.1`),
/// from the list on the "heading 1" style; `None` without one.
pub(crate) fn heading_numbering(sheet: &Sheet<'_>, numbering: Option<&Element>) -> Option<HeadingNumbers> {
    let heading = sheet.id("heading 1")?;
    let num_id = sheet.property(Some(heading), "pPr", "numPr")?.child("numId")?.attr("val")?;
    let root = numbering?;
    let num = root.elements().find(|e| e.name == "num" && e.attr("numId") == Some(num_id))?;
    let abstract_id = num.child("abstractNumId")?.attr("val")?;
    let def = root.elements().find(|e| e.name == "abstractNum" && e.attr("abstractNumId") == Some(abstract_id))?;
    let level = |n: &str| def.elements().find(|e| e.name == "lvl" && e.attr("ilvl") == Some(n));
    // The second level shows how levels join (`%1.%2`); the first alone
    // may be just `%1`.
    let lvl = level("1").or_else(|| level("0"))?;
    let text = lvl.child("lvlText")?.attr("val")?;
    let mut pattern = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                let Some(digit) = chars.next().and_then(|d| d.to_digit(10)) else { continue };
                let format = def
                    .elements()
                    .find(|e| e.name == "lvl" && e.attr("ilvl") == Some(&(digit.saturating_sub(1)).to_string()))
                    .and_then(|l| l.child("numFmt")?.attr("val"));
                pattern.push(match format {
                    Some("lowerRoman") => 'i',
                    Some("upperRoman") => 'I',
                    Some("lowerLetter") => 'a',
                    Some("upperLetter") => 'A',
                    _ => '1',
                });
            }
            // Counting symbols elsewhere would count too.
            c if "1aAiI*αΑ一壹あいアイ".contains(c) => {}
            c => pattern.push(c),
        }
    }
    if !pattern.contains(['1', 'a', 'A', 'i', 'I']) {
        return None;
    }
    // Where each level's text starts: the heading style's indent, else
    // the list level's, when a tab follows the number (Word's default).
    let mut widths: Vec<Option<u64>> = (0..9u8)
        .map(|n| {
            let lvl = level(&n.to_string());
            if lvl.and_then(|l| l.child("suff")?.attr("val")).is_some_and(|s| s != "tab") {
                return None;
            }
            let style = sheet.id(&format!("heading {}", n + 1));
            let left = |ind: &Element| ind.attr("left").or_else(|| ind.attr("start"))?.parse::<u64>().ok();
            style
                .and_then(|id| sheet.property(Some(id), "pPr", "ind"))
                .and_then(left)
                .or_else(|| lvl?.child("pPr")?.child("ind").and_then(left))
                .filter(|w| *w > 0)
        })
        .collect();
    while widths.last() == Some(&None) {
        widths.pop();
    }
    Some(HeadingNumbers { pattern, widths })
}

/// How Word numbers headings: the pattern, and per level where the text
/// starts after the number (Word puts a tab there), in twips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeadingNumbers {
    pub(crate) pattern: String,
    pub(crate) widths: Vec<Option<u64>>,
}

impl HeadingNumbers {
    /// Plain numbering (`1.1`), for headings Word numbers by hand.
    pub(crate) fn plain() -> Self {
        HeadingNumbers { pattern: "1.1".into(), widths: Vec::new() }
    }

    /// The `set heading` rule. With widths, the number sits in a box that
    /// wide, less the gap Typst puts after it, so the titles line up as
    /// Word's do (in the contents too).
    fn rule(&self, levels: u8) -> String {
        let widths = &self.widths[..self.widths.len().min(usize::from(levels))];
        let pattern = typst_str(&self.pattern);
        if widths.iter().all(Option::is_none) {
            return format!("set heading(numbering: {pattern})");
        }
        let widths: Vec<String> = widths.iter().map(|w| w.map_or_else(|| "auto".into(), cm)).collect();
        // A one-item array needs its trailing comma.
        let comma = if widths.len() == 1 { "," } else { "" };
        format!(
            "set heading(numbering: (..n) => {{\n    let number = numbering({pattern}, ..n)\n    \
             // Word puts a tab after the number, to the heading's indent.\n    \
             let width = ({}{comma}).at(n.pos().len() - 1, default: auto)\n    \
             if width == auto {{ number }} else {{ box(width: width - 0.3em, number) }}\n  }})",
            widths.join(", ")
        )
    }
}

/// The `template.typ` source: `#let template(body) = { .. }` with the
/// page, text, paragraph, heading (levels 1 to `levels`) and caption rules.
pub(crate) fn source(
    sheet: &Sheet<'_>,
    body: Option<&str>,
    page: Option<&Page>,
    numbering: Option<&HeadingNumbers>,
    levels: u8,
) -> String {
    let body_style = body.or(sheet.normal);
    let mut rules: Vec<String> = page.map(|p| format!("set page({})", p.args().join(", "))).into_iter().collect();

    let normal = sheet.text(body_style);
    let mut text = Vec::new();
    if let Some(font) = &normal.font {
        text.push(format!("font: {}", sheet.fonts(font)));
    }
    text.push(format!("size: {}", points(normal.size)));
    if let Some(color) = &normal.color {
        text.push(format!("fill: rgb(\"#{color}\")"));
    }
    if let Some((lang, region)) = sheet.language() {
        text.push(format!("lang: {}", typst_str(&lang)));
        if let Some(region) = region {
            text.push(format!("region: {}", typst_str(&region)));
        }
    }
    // Lines as tall as Word's, whichever font is installed.
    text.push(match sheet.metrics {
        Some((ascent, descent)) => format!("top-edge: {}, bottom-edge: -{}", em(ascent), em(descent)),
        None => "top-edge: \"ascender\", bottom-edge: \"descender\"".into(),
    });
    if sheet.hyphenate {
        text.push("hyphenate: true".into());
    }
    rules.push(format!("set text({})", text.join(", ")));

    let spacing = sheet.spacing(body_style);
    let mut par = vec![
        format!("leading: {}", spacing.line.leading(sheet.line_em())),
        // Word's line spacing also opens up the gap between paragraphs;
        // Typst's paragraph spacing replaces the leading there.
        format!("spacing: {}", spacing.line.with_leading(spacing.before + spacing.after, sheet.line_em())),
    ];
    if sheet.value(body_style, "pPr", "jc", "val") == Some("both") {
        par.push("justify: true".into());
    }
    let first = sheet.value(body_style, "pPr", "ind", "firstLine").and_then(|v| v.parse::<i32>().ok());
    let left = sheet.indent(body_style);
    if left != 0 {
        par.push(indent_lines(left, first.unwrap_or(0)));
    } else if let Some(first) = first {
        par.push(format!("first-line-indent: (amount: {}, all: true)", points(f64::from(first) / TWIPS_PER_PT)));
    }
    rules.push(format!("set par({})", par.join(", ")));
    if left != 0 {
        // Word places tables and list items from the margin, not from the
        // body text's indent.
        for element in ["table", "list", "enum"] {
            rules.push(format!("show {element}: set par(first-line-indent: 0pt, hanging-indent: 0pt)"));
        }
    }

    // Word indents list items by the "List Paragraph" style, the marker
    // hanging a quarter inch before the text.
    if let Some(left) = sheet
        .id("list paragraph")
        .and_then(|id| sheet.value(Some(id), "pPr", "ind", "left").or_else(|| sheet.value(Some(id), "pPr", "ind", "start")))
        .and_then(|v| v.parse::<f64>().ok())
    {
        const HANGING: f64 = 360.0;
        let (indent, body) = (points((left - HANGING).max(0.0) / TWIPS_PER_PT), points(HANGING / TWIPS_PER_PT));
        rules.push(format!("set list(indent: {indent}, body-indent: {body})"));
        rules.push(format!("set enum(indent: {indent}, body-indent: {body})"));
    }
    if let Some(numbers) = numbering {
        rules.push(numbers.rule(levels));
    }
    heading_rules(sheet, &normal, &spacing, levels, &mut rules);
    caption_rules(sheet, &mut rules);
    if sheet.footnotes
        && let Some(id) = sheet.id("footnote text")
    {
        rules.push(format!("show footnote.entry: set text(size: {})", points(sheet.text(Some(id)).size)));
    }

    let mut out = String::from(
        "// The look of the imported Word document: its page, text, heading and\n\
         // caption styles. Edit freely; the document uses it through `#show: template`.\n\n",
    );
    if let Some(step) = sheet.tabs {
        out.push_str(&tab_function(step));
    }
    out.push_str("#let template(body) = {\n");
    for rule in rules {
        out.push_str("  ");
        out.push_str(&rule);
        out.push('\n');
    }
    out.push_str("  body\n}\n");
    out
}

/// Each heading level's text and spacing, from its "heading N" style;
/// `body` and `spacing` are the body text's, which headings sit among.
fn heading_rules(sheet: &Sheet<'_>, body: &Text, spacing: &Spacing, levels: u8, rules: &mut Vec<String>) {
    for level in 1..=levels.min(6) {
        let Some(id) = sheet.id(&format!("heading {level}")) else { continue };
        let look = sheet.text(Some(id));
        let space = sheet.spacing(Some(id));
        let selector = format!("heading.where(level: {level})");
        let mut text = Vec::new();
        if let Some(font) = look.font.as_ref().filter(|f| Some(*f) != body.font.as_ref()) {
            text.push(format!("font: {}", sheet.fonts(font)));
        }
        text.push(format!("size: {}", points(look.size)));
        text.push(format!("weight: {}", typst_str(if look.bold { "bold" } else { "regular" })));
        text.extend(look.style_args());
        rules.push(format!("show {selector}: set text({})", text.join(", ")));
        // Word adds the next paragraph's space before to the heading's after,
        // and the line spacing opens up the gaps around the heading's line
        // as it does between paragraphs.
        rules.push(format!(
            "show {selector}: set block(above: {}, below: {})",
            spacing.line.with_leading(space.before.max(spacing.after + spacing.before), sheet.line_em()),
            space.line.with_leading(space.after + spacing.before, sheet.line_em()),
        ));
        if sheet.property(Some(id), "pPr", "pageBreakBefore").is_some() {
            rules.push(format!("show {selector}: it => {{ pagebreak(weak: true); it }}"));
        }
    }
}

/// The caption style's text, and figures aligned with it.
fn caption_rules(sheet: &Sheet<'_>, rules: &mut Vec<String>) {
    let Some(id) = sheet.id("caption") else { return };
    let look = sheet.text(Some(id));
    let mut text = vec![format!("size: {}", points(look.size))];
    if look.bold {
        text.push("weight: \"bold\"".into());
    }
    text.extend(look.style_args());
    rules.push(format!("show figure.caption: set text({})", text.join(", ")));
    // Word aligns pictures and captions with the text unless told not to.
    match sheet.align(Some(id)) {
        None => {
            rules.push("show figure: set align(start)".into());
            // An indented caption style: the picture sits indented with it
            // (in an indented paragraph). A table keeps to the margin.
            let indent = sheet.indent(Some(id));
            if indent > 0 {
                let pt = points(f64::from(indent) / TWIPS_PER_PT);
                rules.push(format!("show figure.where(kind: image): pad.with(left: {pt})"));
            }
        }
        Some("end") => rules.push("show figure: set align(end)".into()),
        Some(_) => {}
    }
}

impl Text {
    /// `style` and `fill` arguments, where set.
    fn style_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.italic {
            args.push("style: \"italic\"".into());
        }
        if let Some(color) = &self.color {
            args.push(format!("fill: rgb(\"#{color}\")"));
        }
        args
    }
}

/// A Typst string literal.
fn typst_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A number with at most two decimals, without trailing zeros.
pub(crate) fn decimal(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[expect(clippy::cast_precision_loss, reason = "page measures are far below 2^52 twips")]
pub(crate) fn cm(twips: u64) -> String {
    format!("{}cm", decimal(twips as f64 / TWIPS_PER_CM))
}

pub(crate) fn points(pt: f64) -> String {
    format!("{}pt", decimal(pt))
}

/// The left indent a `w:ind` sets, in twips (`left`, or `start` as
/// LibreOffice writes it).
pub(crate) fn left_indent(ind: &Element) -> Option<i32> {
    ind.attr("left").or_else(|| ind.attr("start"))?.parse().ok()
}

/// `set par` arguments that move every line of a paragraph `twips` in from
/// the left, with `first` more on its first line. Typst has no left indent
/// for paragraphs; a first-line indent on every paragraph and a hanging
/// indent on the other lines make one.
fn indent_lines(twips: i32, first: i32) -> String {
    let pt = |twips: i32| points(f64::from(twips) / TWIPS_PER_PT);
    format!("first-line-indent: (amount: {}, all: true), hanging-indent: {}", pt(twips + first), pt(twips))
}

/// `set par` arguments for a paragraph indented `twips` from the left.
pub(crate) fn indent_args(twips: i32) -> String {
    indent_lines(twips, 0)
}

fn em(value: f64) -> String {
    format!("{}em", decimal(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    fn xml(source: &str) -> Element {
        parse(source).expect("parses")
    }

    fn page(sect: &str, header: &Margin) -> Page {
        Page::read(&xml(sect), header, &Margin::default())
    }

    #[test]
    fn a_page_number_after_two_tabs_should_sit_right() {
        let header = xml(
            r#"<w:hdr><w:p><w:r><w:tab/></w:r><w:r><w:tab/></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText> PAGE \* MERGEFORMAT</w:instrText></w:r><w:r><w:t>17</w:t></w:r></w:p></w:hdr>"#,
        );
        assert_eq!(margin_part(&header, &HashMap::new()), Margin { number: Some("right"), text: false, images: Vec::new(), height: 240, lines: Vec::new() });
    }

    #[test]
    fn a_header_with_words_should_say_so() {
        let header = xml(r#"<w:hdr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Draft</w:t></w:r></w:p></w:hdr>"#);
        assert_eq!(margin_part(&header, &HashMap::new()), Margin { number: None, text: true, images: Vec::new(), height: 240, lines: Vec::new() });
    }

    #[test]
    fn a_header_past_the_top_margin_should_push_the_text_down() {
        // Two default 12pt lines, 1cm (567 twips) from the edge, end at
        // 567 + 480 twips: past a 1000-twip margin, within a 2000-twip one.
        let header = margin_part(&xml("<w:hdr><w:p/><w:p/></w:hdr>"), &HashMap::new());
        assert_eq!(header.height, 480);
        assert_eq!(page(r#"<w:sectPr><w:pgMar w:top="1000" w:header="567"/></w:sectPr>"#, &header).margin[0], 1047);
        assert_eq!(page(r#"<w:sectPr><w:pgMar w:top="2000" w:header="567"/></w:sectPr>"#, &header).margin[0], 2000);
        // A negative margin is exact.
        assert_eq!(page(r#"<w:sectPr><w:pgMar w:top="-1000" w:header="567"/></w:sectPr>"#, &header).margin[0], 1000);
    }

    #[test]
    fn a_header_picture_should_become_the_header_at_words_distance() {
        let part = xml(
            r#"<w:hdr><w:p><w:r><w:drawing><wp:inline><wp:extent cx="1080000" cy="1080000"/>
            <a:blip r:embed="rId1"/></wp:inline></w:drawing></w:r></w:p></w:hdr>"#,
        );
        let mut header = margin_part(&part, &HashMap::new());
        assert_eq!(header.images, vec![MarginImage { src: "rId1".into(), width: 1_080_000, align: "left" }]);
        header.images[0].src = "media/logo.png".into();
        let cover = page(r#"<w:sectPr><w:pgMar w:top="3856" w:header="567"/></w:sectPr>"#, &header);
        let body = page(r#"<w:sectPr><w:pgMar w:top="3856" w:header="567"/></w:sectPr>"#, &Margin::default());
        assert_eq!(
            cover.change_from(&body).as_deref(),
            Some(r#"#set page(numbering: none, header: align(top, pad(top: 1cm, align(left, image("media/logo.png", width: 3cm)))), header-ascent: 0%)"#)
        );
        // And back: Typst's own header again.
        assert_eq!(body.change_from(&cover).as_deref(), Some("#set page(numbering: none, header: auto, header-ascent: 30%)"));
    }

    #[test]
    fn heading_numbering_should_follow_the_heading_list() {
        let styles = xml(
            r#"<w:styles><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
            <w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style></w:styles>"#,
        );
        let numbering = xml(
            r#"<w:numbering><w:abstractNum w:abstractNumId="5">
            <w:lvl w:ilvl="0"><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/></w:lvl>
            <w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl>
            </w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="5"/></w:num></w:numbering>"#,
        );
        let sheet = Sheet::new(Some(&styles), None, None);
        assert_eq!(heading_numbering(&sheet, Some(&numbering)).map(|n| n.pattern).as_deref(), Some("I.1"));
    }

    #[test]
    fn heading_numbers_should_reach_to_the_headings_indent() {
        let styles = xml(
            r#"<w:styles><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
            <w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:ind w:left="431" w:hanging="431"/></w:pPr></w:style></w:styles>"#,
        );
        let numbering = xml(
            r#"<w:numbering><w:abstractNum w:abstractNumId="5">
            <w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/><w:pPr><w:ind w:left="432"/></w:pPr></w:lvl>
            <w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/><w:pPr><w:ind w:left="576"/></w:pPr></w:lvl>
            <w:lvl w:ilvl="2"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2.%3"/><w:suff w:val="space"/></w:lvl>
            </w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="5"/></w:num></w:numbering>"#,
        );
        let sheet = Sheet::new(Some(&styles), None, None);
        let numbers = heading_numbering(&sheet, Some(&numbering)).expect("numbered");
        // The style's indent wins over the list's; a space after the number has no width.
        assert_eq!(numbers.widths, vec![Some(431), Some(576)]);
        assert!(numbers.rule(1).contains("let width = (0.76cm,).at("), "{}", numbers.rule(1));
        assert_eq!(HeadingNumbers::plain().rule(3), "set heading(numbering: \"1.1\")");
    }

    #[test]
    fn a_section_should_set_only_what_changes() {
        let cover = page(
            r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="3856" w:right="567" w:bottom="851" w:left="1134"/></w:sectPr>"#,
            &Margin::default(),
        );
        let numbered = Margin { number: Some("right"), ..Margin::default() };
        let body = page(
            r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1531" w:right="1134" w:bottom="851" w:left="2268" w:header="709"/></w:sectPr>"#,
            &numbered,
        );
        assert_eq!(
            body.change_from(&cover).as_deref(),
            Some(
                "#set page(margin: (top: 2.7cm, right: 2cm, bottom: 1.5cm, left: 4cm), numbering: \"1\", \
                 number-align: top + right, header-ascent: 1.45cm - 1.2em)"
            )
        );
        assert_eq!(body.change_from(&body).as_deref(), Some("#pagebreak(weak: true)"));
    }

    #[test]
    fn the_template_should_take_text_from_the_body_style() {
        let styles = xml(
            r#"<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:lang w:val="fi-FI"/></w:rPr></w:rPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
            <w:pPr><w:spacing w:before="240" w:after="0" w:line="360" w:lineRule="auto"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Aptos"/><w:sz w:val="22"/></w:rPr></w:style></w:styles>"#,
        );
        let sheet = Sheet::new(Some(&styles), None, None);
        let source = source(&sheet, None, None, None, 3);
        assert!(
            source.contains(
                "set text(font: (\"Aptos\", \"Inter\"), size: 11pt, lang: \"fi\", region: \"FI\", \
                 top-edge: \"ascender\", bottom-edge: \"descender\")"
            ),
            "{source}"
        );
        assert!(source.contains("set par(leading: 0.6em, spacing: 12pt + 0.6em)"), "{source}");
    }

    fn sheet_source(styles: &str, body: Option<&str>, edit: impl FnOnce(&mut Sheet<'_>)) -> String {
        let styles = xml(&format!("<w:styles>{styles}</w:styles>"));
        let mut sheet = Sheet::new(Some(&styles), None, None);
        edit(&mut sheet);
        source(&sheet, body, None, None, 3)
    }

    #[test]
    fn a_known_font_should_set_lines_as_tall_as_words() {
        let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
            <w:rPr><w:rFonts w:ascii="Trebuchet MS"/></w:rPr></w:style>"#;
        let source = sheet_source(styles, None, |_| {});
        assert!(source.contains("top-edge: 0.94em, bottom-edge: -0.22em"), "{source}");
    }

    #[test]
    fn an_unknown_font_should_keep_its_own_ascender_and_descender() {
        let source = sheet_source("", None, |_| {});
        assert!(source.contains("top-edge: \"ascender\", bottom-edge: \"descender\""), "{source}");
    }

    #[test]
    fn the_language_most_text_is_in_should_win_over_the_styles() {
        let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
            <w:rPr><w:lang w:val="fi-FI"/></w:rPr></w:style>"#;
        let source = sheet_source(styles, None, |sheet| sheet.text_language = Some("en-GB".into()));
        assert!(source.contains("lang: \"en\", region: \"GB\""), "{source}");
    }

    #[test]
    fn word_hyphenating_should_turn_hyphenation_on() {
        let source = sheet_source("", None, |sheet| sheet.hyphenate = true);
        assert!(source.contains("hyphenate: true"), "{source}");
    }

    #[test]
    fn an_indented_body_style_should_indent_every_line_but_not_tables_or_lists() {
        let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
            <w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:basedOn w:val="Normal"/>
            <w:pPr><w:ind w:left="2608"/></w:pPr></w:style>"#;
        let source = sheet_source(styles, Some("Body"), |_| {});
        assert!(source.contains("first-line-indent: (amount: 130.4pt, all: true), hanging-indent: 130.4pt"), "{source}");
        assert!(source.contains("show table: set par(first-line-indent: 0pt, hanging-indent: 0pt)"), "{source}");
        assert!(source.contains("show list: set par(first-line-indent: 0pt, hanging-indent: 0pt)"), "{source}");
    }

    #[test]
    fn an_indented_caption_style_should_indent_picture_figures() {
        let styles = r#"<w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/>
            <w:pPr><w:ind w:left="2608"/></w:pPr></w:style>"#;
        let source = sheet_source(styles, None, |_| {});
        assert!(source.contains("show figure.where(kind: image): pad.with(left: 130.4pt)"), "{source}");
    }

    /// The Typst lines of a header part, with `styles` and no line heights.
    fn header_lines(styles: &str, header: &str) -> Vec<String> {
        let styles = xml(&format!("<w:styles>{styles}</w:styles>"));
        let sheet = Sheet::new(Some(&styles), None, None);
        margin_lines(&xml(header), &sheet, &HashMap::new())
    }

    #[test]
    fn header_text_after_tabs_should_be_placed_at_the_paragraphs_stops() {
        // The style's centre and right stops are cleared; the paragraph's
        // own left stops hold the text.
        let styles = r#"<w:style w:type="paragraph" w:styleId="Header"><w:name w:val="header"/><w:pPr><w:tabs>
            <w:tab w:val="center" w:pos="4819"/><w:tab w:val="right" w:pos="9638"/></w:tabs></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="Own"><w:basedOn w:val="Header"/><w:pPr><w:tabs>
            <w:tab w:val="clear" w:pos="4819"/><w:tab w:val="clear" w:pos="9638"/></w:tabs></w:pPr></w:style>"#;
        let header = r#"<w:hdr><w:p><w:pPr><w:pStyle w:val="Own"/><w:tabs><w:tab w:val="left" w:pos="4820"/></w:tabs></w:pPr>
            <w:r><w:t>Names</w:t></w:r><w:r><w:tab/></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Date</w:t></w:r></w:p></w:hdr>"#;
        assert_eq!(
            header_lines(styles, header),
            vec![r#"block(width: 100%, height: 12pt, text(size: 10pt, { place([#"Names"]) ; place(dx: 8.5cm, [#strong("Date")]) }))"#]
        );
    }

    #[test]
    fn page_fields_in_a_header_should_count_instead_of_showing_word_s_numbers() {
        let header = r#"<w:hdr><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>12</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>12</w:t></w:r></w:fldSimple></w:p></w:hdr>"#;
        let lines = header_lines("", header);
        assert!(
            lines[0].contains(r##"[#context counter(page).display()#" of "#context counter(page).final().first()]"##),
            "{lines:?}"
        );
    }

    #[test]
    fn text_after_a_right_tab_stop_should_end_at_it() {
        let header = r#"<w:hdr><w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="9638"/></w:tabs></w:pPr>
            <w:r><w:tab/></w:r><w:r><w:t>Draft</w:t></w:r></w:p></w:hdr>"#;
        let lines = header_lines("", header);
        assert!(lines[0].contains(r#"place(dx: 17cm - 30cm, box(width: 30cm, align(right, [#"Draft"])))"#), "{lines:?}");
    }

    #[test]
    fn a_header_with_text_should_float_its_pictures_over_the_lines() {
        let image = MarginImage { src: "media/logo.png".into(), width: 1_080_000, align: "left" };
        let header = marginal(&[image], &["block()".into()], None, true, 567);
        assert_eq!(header, r#"align(top, pad(top: 1cm, { place(top + left, image("media/logo.png", width: 3cm)) ; stack(block()) }))"#);
    }
}
