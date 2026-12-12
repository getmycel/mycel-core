//! Office Open XML documents (`.docx`): Word, LibreOffice and Google Docs.
//!
//! Reads `word/document.xml` with its styles (headings, quotes, code),
//! numbering (lists), relationships (links, images) and the core properties
//! (title), with captions as figures and tables of contents as outlines.
//! Footnotes, comments, text boxes, headers and footers aren't
//! converted and are counted in the notes.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use mycel_doc_model::{Mark, Node, kind, mark};
use serde_json::Map;
use zip::ZipArchive;

use crate::inline::{Inlines, link, plain};
use crate::markdown::list;
use crate::table::{Cell, markup, table, table_source};
use crate::xml::{Element, parse};
use tables::CellMargins;
use template::{Align, Lines, Margin, Page, Sheet, Stop};

mod tables;
mod template;
use crate::{ConvertError, Converted, File, left_out};

/// A part (XML or image) bigger than this isn't unpacked (zip bombs).
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
/// EMUs (English Metric Units) per twip: sizes in `sectPr` are twips,
/// drawing sizes EMUs.
const EMU_PER_TWIP: u64 = 635;
/// The share of a taller line's extra height above its baseline.
const ABOVE: f64 = 0.8;

/// Converts the `.docx` in `bytes`.
pub(crate) fn convert(bytes: &[u8]) -> Result<Converted, ConvertError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    let document = read_xml(&mut zip, "word/document.xml")?.ok_or(ConvertError::MissingPart("word/document.xml"))?;
    let rels = read_xml(&mut zip, "word/_rels/document.xml.rels")?.map_or_default(|r| rels(&r));
    let styles_xml = read_xml(&mut zip, "word/styles.xml")?;
    let numbering_xml = read_xml(&mut zip, "word/numbering.xml")?;
    let theme_xml = read_xml(&mut zip, "word/theme/theme1.xml")?;
    let fonts_xml = read_xml(&mut zip, "word/fontTable.xml")?;
    let title = read_xml(&mut zip, "docProps/core.xml")?
        .and_then(|core| core.child("title").map(Element::text))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let body = document.child("body").ok_or(ConvertError::MissingPart("w:body"))?;
    let mut sheet = Sheet::new(styles_xml.as_ref(), theme_xml.as_ref(), fonts_xml.as_ref());
    let lines = sheet.lines();
    let mut margin_images = Vec::new();
    let (pages, margin_text) = pages(&mut zip, body, &rels, &sheet, &lines, &mut margin_images)?;

    let styles = styles_xml.as_ref().map_or_default(Styles::read);
    let numbering = numbering_xml.as_ref().map_or_default(Numbering::read);
    let mut ctx = Context::new(rels, styles, numbering, text_width(body), pages, lines, sheet.indents());
    ctx.tab_stops = sheet.tab_stops();
    ctx.table_margins = sheet.table_margins();
    ctx.footnote_part = Notes::read(&mut zip, "footnotes")?;
    ctx.endnote_part = Notes::read(&mut zip, "endnotes")?;
    if let Some(settings) = read_xml(&mut zip, "word/settings.xml")? {
        if let Some(step) = settings.child("defaultTabStop").and_then(|s| s.attr("val")?.parse::<u64>().ok()) {
            ctx.default_tab = step;
        }
        sheet.hyphenate = settings.child("autoHyphenation").is_some_and(|a| a.attr("val").is_none_or(|v| !matches!(v, "0" | "false" | "off")));
    }
    let blocks = ctx.body(body);
    sheet.text_language = ctx.text_language().map(String::from);
    sheet.tabs = ctx.tabs.then_some(ctx.default_tab);
    sheet.footnotes = ctx.notes > 0;

    let heading_numbers = ctx
        .numbered_headings
        .then(|| template::heading_numbering(&sheet, numbering_xml.as_ref()).unwrap_or_else(template::HeadingNumbers::plain));
    let levels = ctx.deepest_heading.max(3);
    let template = template::source(&sheet, ctx.body_style(), ctx.pages.last(), heading_numbers.as_ref(), levels);
    let mut files = vec![File { path: TEMPLATE_FILE.into(), data: template.into_bytes() }];
    let mut images = std::mem::take(&mut ctx.images);
    for target in margin_images {
        if !images.contains(&target) {
            images.push(target);
        }
    }
    for target in images {
        match read_bytes(&mut zip, &format!("word/{target}"))? {
            Some(data) => files.push(File { path: target, data }),
            None => ctx.missing_images += 1,
        }
    }
    let notes = [
        left_out(ctx.footnotes, "footnote", "footnotes"),
        left_out(ctx.comments, "comment", "comments"),
        left_out(ctx.missing_images, "missing image", "missing images"),
        margin_text.then(|| "header and footer text left out (page numbers kept)".to_string()),
    ];
    // The template's `tab` comes in beside it when a line uses one.
    let items: Vec<&str> = if ctx.tabs { vec!["template", "tab"] } else { Vec::new() };
    let template = serde_json::json!({ "package": TEMPLATE_FILE, "items": items, "name": "template", "args": [] });
    Ok(Converted {
        title,
        doc: Node::new(kind::DOC).attr("template", template).with(blocks),
        files,
        references: Vec::new(),
        notes: notes.into_iter().flatten().collect(),
    })
}

/// The template written beside a converted `.docx`.
const TEMPLATE_FILE: &str = "template.typ";

/// Each section's page, in order, with its header and footer read (a
/// section without its own inherits the one before's); and whether any of
/// them holds text left out (beyond what their lines hold). Their pictures' files are added
/// to `images`; `lines` are the paragraph styles' line heights.
fn pages(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    body: &Element,
    rels: &HashMap<String, Rel>,
    sheet: &Sheet<'_>,
    lines: &HashMap<String, Lines>,
    images: &mut Vec<String>,
) -> Result<(Vec<Page>, bool), ConvertError> {
    let mut sections = Vec::new();
    template::collect(body, "sectPr", &mut sections);
    let mut out = Vec::with_capacity(sections.len());
    let (mut header, mut footer) = (Margin::default(), Margin::default());
    let mut text = false;
    for sect in sections {
        for (reference, margin) in [("headerReference", &mut header), ("footerReference", &mut footer)] {
            let target = sect
                .elements()
                .find(|e| e.name == reference && e.attr("type") == Some("default"))
                .and_then(|e| rels.get(e.attr("id")?))
                .map(|rel| rel.target.clone());
            if let Some(target) = target {
                let part = read_xml(zip, &format!("word/{target}"))?;
                *margin = part.as_ref().map_or_default(|part| template::margin_part(part, lines));
                if margin.text
                    && let Some(part) = &part
                {
                    margin.lines = template::margin_lines(part, sheet, lines);
                }
                resolve_images(zip, &target, margin, images)?;
            }
        }
        // Text the lines couldn't hold (a text box) is left out.
        text |= [&header, &footer].iter().any(|m| m.text && m.lines.is_empty());
        out.push(Page::read(sect, &header, &footer));
    }
    Ok((out, text))
}

/// Points a header or footer's pictures at their files, through the part's
/// own relationships (`word/_rels/header1.xml.rels`), and adds the files to
/// `images`. A picture without a file is dropped.
fn resolve_images(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    part: &str,
    margin: &mut Margin,
    images: &mut Vec<String>,
) -> Result<(), ConvertError> {
    if margin.images.is_empty() {
        return Ok(());
    }
    let (dir, name) = part.rsplit_once('/').map_or(("", part), |(d, n)| (d, n));
    let rels_path = if dir.is_empty() { format!("word/_rels/{name}.rels") } else { format!("word/{dir}/_rels/{name}.rels") };
    let part_rels = read_xml(zip, &rels_path)?.map_or_default(|r| rels(&r));
    margin.images.retain_mut(|image| {
        let Some(rel) = part_rels.get(&image.src).filter(|r| !r.external) else { return false };
        // Targets are relative to the part's folder, which is `word/` itself
        // for every part Word writes.
        image.src = if dir.is_empty() { rel.target.clone() } else { format!("{dir}/{}", rel.target) };
        if !images.contains(&image.src) {
            images.push(image.src.clone());
        }
        true
    });
    Ok(())
}

/// Reads and parses an XML part; `None` when the part doesn't exist.
fn read_xml(zip: &mut ZipArchive<Cursor<&[u8]>>, part: &str) -> Result<Option<Element>, ConvertError> {
    let Some(bytes) = read_bytes(zip, part)? else { return Ok(None) };
    let text = String::from_utf8(bytes).map_err(|_| ConvertError::Xml {
        part: part.to_string(),
        message: "not UTF-8".into(),
    })?;
    parse(&text).map(Some).map_err(|message| ConvertError::Xml { part: part.to_string(), message })
}

/// Reads a part's bytes; `None` when it doesn't exist.
fn read_bytes(zip: &mut ZipArchive<Cursor<&[u8]>>, part: &str) -> Result<Option<Vec<u8>>, ConvertError> {
    let file = match zip.by_name(part) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut data = Vec::new();
    file.take(MAX_PART_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| ConvertError::Zip(zip::result::ZipError::Io(e)))?;
    if data.len() as u64 > MAX_PART_BYTES {
        return Err(ConvertError::TooBig(part.to_string()));
    }
    Ok(Some(data))
}

/// A relationship target: a link's URL or a part's path below `word/`.
#[derive(Debug, Clone)]
struct Rel {
    target: String,
    external: bool,
}

fn rels(root: &Element) -> HashMap<String, Rel> {
    root.elements()
        .filter_map(|rel| {
            let id = rel.attr("Id")?;
            let target = rel.attr("Target")?;
            let external = rel.attr("TargetMode") == Some("External");
            // Targets are relative to `word/`; some writers make them absolute.
            let target = target.strip_prefix("/word/").unwrap_or(target).to_string();
            Some((id.to_string(), Rel { target, external }))
        })
        .collect()
}

/// The footnotes or endnotes part: each note by its id, and the part's
/// own relationships (a picture in a note is found through them).
#[derive(Debug, Default)]
struct Notes {
    notes: HashMap<String, Element>,
    rels: HashMap<String, Rel>,
}

impl Notes {
    /// Reads `word/<name>.xml` (`footnotes`, `endnotes`) and its relationships;
    /// empty when the document has none. Word's separator lines are notes
    /// too, with a `w:type`: they are left out.
    fn read(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Self, ConvertError> {
        let Some(root) = read_xml(zip, &format!("word/{name}.xml"))? else { return Ok(Self::default()) };
        let notes = root
            .elements()
            .filter(|note| note.attr("type").is_none_or(|t| t == "normal"))
            .filter_map(|note| Some((note.attr("id")?.to_string(), note.clone())))
            .collect();
        let rels = read_xml(zip, &format!("word/_rels/{name}.xml.rels"))?.map_or_default(|r| rels(&r));
        Ok(Self { notes, rels })
    }
}

/// What a paragraph style turns a paragraph into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Heading(u8),
    Quote,
    Code,
    /// A plain paragraph aligned on its own (`center`, `end`): a cover
    /// page's title. Neighbours laid out alike share one `#align(..)[..]`.
    Aligned(&'static str, Option<ParSet>),
    /// A plain paragraph pushed right by leading tabs, by this many twips:
    /// `#pad(left: ..)[..]`.
    Indented(u64, Option<ParSet>),
    /// A plain paragraph with its own line or paragraph spacing:
    /// `#block[#set par(..) ..]`.
    Spaced(ParSet),
}

/// Line and paragraph spacing a paragraph sets itself, in tenths of a
/// point (whole numbers, so neighbours compare equal).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ParSet {
    /// Each only when it differs from the paragraph's style.
    leading: Option<u32>,
    spacing: Option<u32>,
    /// The paragraph's left indent, in twips. Every plain paragraph has one
    /// while the document is read; once the body text's style is known
    /// ([`Context::settle_indent`]) it is kept only where it differs from
    /// that style's, which the template sets.
    indent: Option<i32>,
    /// The space above and below the paragraph where its own `before` or
    /// `after` differs from its style's: what Word leaves between it and a
    /// neighbour of that style, as `#block(above: .., below: ..)`.
    above: Option<u32>,
    below: Option<u32>,
    /// Room a line taller than its text (a big paragraph mark) takes above
    /// and below it, in decipoints, as `#block(inset: ..)`: unlike the
    /// spacing it counts next to a `#v`.
    taller: Option<(u32, u32)>,
}

impl ParSet {
    fn is_empty(self) -> bool {
        self.leading.is_none()
            && self.spacing.is_none()
            && self.indent.is_none()
            && self.above.is_none()
            && self.below.is_none()
            && self.taller.is_none()
    }

    /// `#block`'s `above`, `below` and `inset` arguments, those that are set.
    fn block_args(self) -> serde_json::Value {
        let pt = |decipoints: u32| template::points(f64::from(decipoints) / 10.0);
        let inset = self.taller.map(|(top, bottom)| format!("(top: {}, bottom: {})", pt(top), pt(bottom)));
        [("above", self.above.map(pt)), ("below", self.below.map(pt)), ("inset", inset)]
            .into_iter()
            .filter_map(|(name, value)| Some(serde_json::json!({ "name": name, "value": value? })))
            .collect()
    }
}

impl Role {
    /// The function a laid-out paragraph is wrapped in: its name, its
    /// arguments and the spacing set inside it.
    fn wrapper(self) -> Option<(&'static str, serde_json::Value, Option<ParSet>)> {
        Some(match self {
            Role::Aligned(align, set) => ("align", serde_json::json!([{ "name": null, "value": align }]), set),
            Role::Indented(twips, set) => {
                ("pad", serde_json::json!([{ "name": "left", "value": template::cm(twips) }]), set)
            }
            Role::Spaced(set) => ("block", set.block_args(), Some(set)),
            Role::Heading(_) | Role::Quote | Role::Code => return None,
        })
    }
}

/// A list reference: `(numId, ilvl)`.
type NumRef = (String, u8);

/// What a style says about its paragraphs: a role and list numbering.
type StyleInfo = (Option<Role>, Option<NumRef>);

/// Paragraph and character styles, resolved through `basedOn`.
#[derive(Debug, Default)]
struct Styles {
    /// Paragraph style id → what it gives its paragraphs.
    styles: HashMap<String, StyleInfo>,
    /// Character style id → the marks it gives its runs (LibreOffice writes
    /// bold as the "Strong" style).
    chars: HashMap<String, Vec<Mark>>,
}

impl Styles {
    fn read(root: &Element) -> Self {
        let chars = Self::read_chars(root);
        Self { styles: Self::read_paragraphs(root), chars }
    }

    fn read_chars(root: &Element) -> HashMap<String, Vec<Mark>> {
        // Style id → (basedOn, rPr, is code).
        let raw: HashMap<&str, (Option<&str>, Option<&Element>, bool)> = root
            .elements()
            .filter(|e| e.name == "style" && e.attr("type") == Some("character"))
            .filter_map(|style| {
                let id = style.attr("styleId")?;
                let name = style.child("name").and_then(|n| n.attr("val")).unwrap_or(id).to_ascii_lowercase();
                let based_on = style.child("basedOn").and_then(|b| b.attr("val"));
                // A link's underline is how links look; the link mark says it.
                let link_look =
                    matches!(name.as_str(), "hyperlink" | "followedhyperlink" | "internet link" | "visited internet link");
                let rpr = style.child("rPr").filter(|_| !link_look);
                Some((id, (based_on, rpr, is_code_style(&name))))
            })
            .collect();
        let placeholders: Vec<&str> = root
            .elements()
            .filter(|e| e.name == "style" && e.attr("type") == Some("character"))
            .filter(|style| style.child("name").and_then(|n| n.attr("val")) == Some("Placeholder Text"))
            .filter_map(|style| style.attr("styleId"))
            .collect();
        raw.keys()
            .map(|id| {
                // Ancestors first, so a style's own properties win.
                let mut chain = Vec::new();
                let mut at = Some(*id);
                while let Some(current) = at.filter(|c| !chain.contains(c)) {
                    let Some((based_on, _, _)) = raw.get(current) else { break };
                    chain.push(current);
                    at = *based_on;
                }
                let mut marks = Vec::new();
                for current in chain.iter().rev() {
                    let Some((_, rpr, code)) = raw.get(current) else { continue };
                    if let Some(rpr) = rpr {
                        run_marks(rpr, &mut marks);
                    }
                    if *code {
                        set(&mut marks, plain(mark::CODE));
                    }
                }
                // A style's color is the look of a link or a theme, not
                // something the writer chose for this text. Placeholder
                // text ("Thesis title" in a form) is the exception: its grey
                // says it is still to be filled in.
                if !placeholders.contains(id) {
                    marks.retain(|m| m.kind != mark::COLOR);
                }
                ((*id).to_string(), marks)
            })
            .collect()
    }

    fn read_paragraphs(root: &Element) -> HashMap<String, StyleInfo> {
        // Style id → (basedOn, own role, own numbering).
        let mut raw: HashMap<String, (Option<String>, StyleInfo)> = HashMap::new();
        for style in root.elements().filter(|e| e.name == "style" && e.attr("type") == Some("paragraph")) {
            let Some(id) = style.attr("styleId") else { continue };
            let name = style.child("name").and_then(|n| n.attr("val")).unwrap_or(id).to_ascii_lowercase();
            let ppr = style.child("pPr");
            let outline = ppr.and_then(|p| p.child("outlineLvl")).and_then(|o| o.attr("val")?.parse::<u8>().ok());
            let role = role_from_name(&name).or_else(|| outline.filter(|l| *l < 6).map(|l| Role::Heading(l + 1)));
            let numbering = ppr.and_then(num_pr);
            let based_on = style.child("basedOn").and_then(|b| b.attr("val")).map(String::from);
            raw.insert(id.to_string(), (based_on, (role, numbering)));
        }
        raw.keys()
            .map(|id| {
                let (mut role, mut numbering) = (None, None);
                let mut seen = HashSet::new();
                let mut at = Some(id.as_str());
                while let Some(current) = at.filter(|c| seen.insert(*c)) {
                    let Some((based_on, (r, n))) = raw.get(current) else { break };
                    role = role.or(*r);
                    numbering = numbering.or_else(|| n.clone());
                    at = based_on.as_deref();
                }
                (id.clone(), (role, numbering))
            })
            .collect()
    }

    fn get(&self, id: &str) -> StyleInfo {
        self.styles.get(id).cloned().unwrap_or_default()
    }
}

/// A role from a style's name, the way Word, LibreOffice and Google Docs
/// name their built-in styles.
fn role_from_name(name: &str) -> Option<Role> {
    if name == "title" {
        return Some(Role::Heading(1));
    }
    if let Some(level) = name.strip_prefix("heading").map(str::trim).and_then(|n| n.parse::<u8>().ok()) {
        return Some(Role::Heading(level.clamp(1, 6)));
    }
    if matches!(name, "quote" | "intense quote" | "quotations" | "block quotation" | "block text") {
        return Some(Role::Quote);
    }
    if matches!(name, "preformatted text" | "html preformatted" | "source text" | "source code" | "code") {
        return Some(Role::Code);
    }
    None
}

/// The `(numId, ilvl)` of a `pPr`'s `numPr`.
fn num_pr(ppr: &Element) -> Option<NumRef> {
    let num = ppr.child("numPr")?;
    let id = num.child("numId")?.attr("val")?.to_string();
    let level = num.child("ilvl").and_then(|l| l.attr("val")?.parse().ok()).unwrap_or(0);
    Some((id, level))
}

/// List definitions: whether each level is numbered, and where it starts.
#[derive(Debug, Default)]
struct Numbering {
    /// numId → level → (ordered, start).
    lists: HashMap<String, HashMap<u8, (bool, u64)>>,
}

impl Numbering {
    fn read(root: &Element) -> Self {
        let mut abstracts: HashMap<&str, HashMap<u8, (bool, u64)>> = HashMap::new();
        for def in root.elements().filter(|e| e.name == "abstractNum") {
            let Some(id) = def.attr("abstractNumId") else { continue };
            let levels = def
                .elements()
                .filter(|e| e.name == "lvl")
                .filter_map(|lvl| {
                    let level = lvl.attr("ilvl")?.parse().ok()?;
                    let format = lvl.child("numFmt").and_then(|f| f.attr("val")).unwrap_or("decimal");
                    let start = lvl.child("start").and_then(|s| s.attr("val")?.parse().ok()).unwrap_or(1);
                    Some((level, (!matches!(format, "bullet" | "none"), start)))
                })
                .collect();
            abstracts.insert(id, levels);
        }
        let lists = root
            .elements()
            .filter(|e| e.name == "num")
            .filter_map(|num| {
                let id = num.attr("numId")?;
                let abs = num.child("abstractNumId")?.attr("val")?;
                Some((id.to_string(), abstracts.get(abs).cloned().unwrap_or_default()))
            })
            .collect();
        Self { lists }
    }

    /// Whether level `level` of list `id` is numbered, and its start.
    fn level(&self, id: &str, level: u8) -> (bool, u64) {
        self.lists.get(id).and_then(|l| l.get(&level)).copied().unwrap_or((false, 1))
    }
}

/// Word's default text width in twips: a Letter page (8.5in) less two 1in
/// margins. Used when a document doesn't give its page size (pandoc).
const DEFAULT_TEXT_TWIPS: u64 = 12_240 - 2 * 1_440;

/// The page's text width in EMUs, from the last section's page size and
/// margins.
fn text_width(body: &Element) -> u64 {
    let given = || {
        let sect = body.child("sectPr")?;
        let page: u64 = sect.child("pgSz")?.attr("w")?.parse().ok()?;
        let margins = sect.child("pgMar");
        let margin = |side: &str| margins.and_then(|m| m.attr(side)?.parse::<u64>().ok()).unwrap_or(0);
        page.checked_sub(margin("left") + margin("right")).filter(|w| *w > 0)
    };
    given().unwrap_or(DEFAULT_TEXT_TWIPS) * EMU_PER_TWIP
}

/// One converted paragraph, before lists and runs of styles are grouped.
#[derive(Debug)]
enum Piece {
    /// A plain, heading, quote or code paragraph's blocks.
    Blocks(Option<Role>, Vec<Node>),
    /// A heading's blocks, with its level and the space before it (points),
    /// which Word keeps at the top of a page after a page or section break.
    Heading(u8, f64, Vec<Node>),
    /// A list item: `(numId, level)` and its blocks.
    Item(String, u8, Vec<Node>),
    /// A table (a `rawTypst` `#table(..)`), which a caption may wrap.
    Table(Node),
    /// A numbered caption, to pair with the image or table next to it.
    Caption(Caption),
    /// An empty paragraph, and the height it takes in Word (points).
    Blank(f64),
}

impl Piece {
    /// Nothing to show: a paragraph whose content was left out.
    fn is_empty(&self) -> bool {
        matches!(self, Piece::Blocks(_, blocks) | Piece::Heading(_, _, blocks) if blocks.is_empty())
    }

    /// A page break or a new section's page.
    fn starts_page(&self) -> bool {
        let Piece::Blocks(_, blocks) = self else { return false };
        blocks.first().and_then(raw_source).is_some_and(breaks_page)
    }

    /// Ends with a page break or a new section's page, so what follows
    /// starts a page.
    fn ends_page(&self) -> bool {
        let Piece::Blocks(_, blocks) = self else { return false };
        blocks.last().and_then(raw_source).is_some_and(breaks_page)
    }
}

/// Raw Typst that starts a new page.
fn breaks_page(source: &str) -> bool {
    source.starts_with("#pagebreak") || source.starts_with("#set page")
}

/// `#v(..)` of `points`, as a raw block.
fn vertical_space(points: f64) -> Node {
    Node::new(kind::RAW_TYPST).attr("source", format!("#v({})", template::points(points)))
}

/// A heading piece as plain blocks with its role. Typst drops a heading's
/// space above at the top of a page, where Word keeps it after a forced
/// break (`starts_page`): there it goes into `out` as a `#v` first.
fn unfold_heading(out: &mut Vec<Node>, piece: Piece, starts_page: bool) -> Piece {
    match piece {
        Piece::Heading(level, before, blocks) => {
            if starts_page && before > 0.0 {
                out.push(vertical_space(before));
            }
            Piece::Blocks(Some(Role::Heading(level)), blocks)
        }
        piece => piece,
    }
}

/// Adds a paragraph's `blocks` to `out`: quote, code and aligned
/// paragraphs join the one before when it has the same role (`last`).
fn place(out: &mut Vec<Node>, role: Option<Role>, last: Option<Role>, blocks: Vec<Node>) {
    match role {
        Some(Role::Quote) if last == role => {
            if let Some(quote) = out.last_mut() {
                quote.content.extend(blocks);
            }
        }
        Some(Role::Quote) => out.push(Node::new(kind::BLOCKQUOTE).with(blocks)),
        Some(Role::Code) => {
            let text: String = blocks.iter().map(plain_text).collect::<Vec<_>>().join("\n");
            match out.last_mut() {
                Some(code) if last == role => append_code(code, &text),
                _ => out.push(Node::new(kind::CODE_BLOCK).with(vec![Node::text(text, Vec::new())])),
            }
        }
        Some(laid_out) => match (laid_out.wrapper(), out.last_mut()) {
            (Some((name, _, set)), Some(previous)) if last == role && around(name, set).is_none() => previous.content.extend(blocks),
            (Some((name, args, set)), _) => {
                let node = wrapped(name, args, set, blocks);
                out.push(match around(name, set) {
                    Some(args) => Node::new(kind::FUNCTION_BLOCK).attr("name", "block").attr("args", args).attr("hasBody", true).with(vec![node]),
                    None => node,
                });
            }
            (None, _) => out.extend(blocks),
        },
        None => out.extend(blocks),
    }
}

/// The `#block(inset: ..)` around a paragraph wrapped in `name` whose line
/// is taller than its text, when `name` can't take it (`align`, `pad`).
/// (Their own space above and below stays out: LibreOffice's render of a
/// centred cover matched without it.)
fn around(name: &str, set: Option<ParSet>) -> Option<serde_json::Value> {
    let taller = set?.taller?;
    (name != "block").then(|| ParSet { taller: Some(taller), ..ParSet::default() }.block_args())
}

/// Paragraph spacing set inside a wrapper around one paragraph changes
/// nothing, so it is dropped (and a `#block` left with nothing to do);
/// then neighbours that match share one wrapper.
fn tidy(blocks: Vec<Node>) -> Vec<Node> {
    let sets = |node: &Node| node.content.first().and_then(raw_source).is_some_and(|s| s.starts_with("#set par("));
    let mut out: Vec<Node> = Vec::with_capacity(blocks.len());
    for mut node in blocks {
        if node.kind == kind::FUNCTION_BLOCK && node.content.len() == 2 && sets(&node) {
            if let Some(leading) = node.content.first().and_then(raw_source).and_then(without_spacing) {
                node.content[0] = Node::new(kind::RAW_TYPST).attr("source", leading);
            } else {
                node.content.remove(0);
                if node.str_attr("name") == Some("block") && node.attrs.get("args").and_then(serde_json::Value::as_array).is_none_or(Vec::is_empty) {
                    out.extend(node.content);
                    continue;
                }
            }
        }
        match out.last_mut() {
            Some(previous)
                if node.kind == kind::FUNCTION_BLOCK
                    && previous.kind == kind::FUNCTION_BLOCK
                    && previous.attrs.get("name") == node.attrs.get("name")
                    && previous.attrs.get("args") == node.attrs.get("args")
                    && !sets(previous)
                    && !sets(&node) =>
            {
                previous.content.extend(node.content);
            }
            _ => out.push(node),
        }
    }
    out
}

/// Whether `node` is a `#block(below: ..)`: a paragraph that sets the space
/// after it.
fn sets_below(node: &Node) -> bool {
    node.kind == kind::FUNCTION_BLOCK
        && node.str_attr("name") == Some("block")
        && node
            .attrs
            .get("args")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|args| args.iter().any(|arg| arg.get("name").and_then(serde_json::Value::as_str) == Some("below")))
}

/// `#set par(leading: x, spacing: y)` without its `spacing`; `None` when
/// nothing is left.
fn without_spacing(source: &str) -> Option<String> {
    let args = source.strip_prefix("#set par(")?.strip_suffix(')')?;
    let kept: Vec<&str> = args.split(", ").filter(|arg| !arg.starts_with("spacing:")).collect();
    (!kept.is_empty()).then(|| format!("#set par({})", kept.join(", ")))
}

/// `#name(args)[..]` around `blocks`, kept editable; spacing a paragraph
/// sets itself becomes a `set par` at its start.
fn wrapped(name: &str, args: serde_json::Value, set: Option<ParSet>, blocks: Vec<Node>) -> Node {
    let set = set.and_then(|set| {
        let pt = |decipoints: u32| template::points(f64::from(decipoints) / 10.0);
        let mut args: Vec<String> = [("leading", set.leading), ("spacing", set.spacing)]
            .into_iter()
            .filter_map(|(name, value)| Some(format!("{name}: {}", pt(value?))))
            .collect();
        args.extend(set.indent.map(template::indent_args));
        // Only space above and below (the block's own arguments) sets nothing.
        (!args.is_empty()).then(|| Node::new(kind::RAW_TYPST).attr("source", format!("#set par({})", args.join(", "))))
    });
    Node::new(kind::FUNCTION_BLOCK)
        .attr("name", name)
        .attr("args", args)
        .attr("hasBody", true)
        .with(set.into_iter().chain(blocks).collect())
}

/// A caption paragraph (`Figure 1: A cat`).
#[derive(Debug)]
struct Caption {
    /// The number sequence (`SEQ Figure` → `Figure`).
    name: String,
    /// The text after the number, as inlines.
    text: Vec<Node>,
    /// The paragraph as written, for when nothing can be paired with it.
    original: Vec<Node>,
    /// What came between the number and the text (`": "`, `" "`), with
    /// spaces as one.
    separator: String,
}

/// State while walking the document.
#[derive(Debug)]
struct Context {
    rels: HashMap<String, Rel>,
    styles: Styles,
    numbering: Numbering,
    text_width_emu: u64,
    /// Items seen per `(numId, level)`, so a list interrupted by a paragraph
    /// goes on counting where it stopped.
    counters: HashMap<(String, u8), u64>,
    /// Image targets (below `word/`) to copy, in order.
    images: Vec<String>,
    footnotes: usize,
    comments: usize,
    missing_images: usize,
    /// Fields open at this point (`w:fldChar` begin … end), innermost last.
    /// They can span paragraphs: a table of contents does.
    fields: Vec<Field>,
    /// Whether any heading is numbered (Word numbers headings through a
    /// list on the heading style).
    numbered_headings: bool,
    /// Characters of body text per paragraph style id ("" for none).
    body_text: HashMap<String, usize>,
    /// The deepest heading level used.
    deepest_heading: u8,
    /// Each section's page, in order.
    pages: Vec<Page>,
    /// The section being read.
    section: usize,
    /// Each paragraph style's lines (`""` for none): empty paragraphs' height, spacing.
    lines: HashMap<String, Lines>,
    /// Table cells open: their empty paragraphs are left out, not spaced.
    cells: usize,
    /// The distance between default tab stops, in twips.
    default_tab: u64,
    /// Each paragraph style's left indent in twips (`""` for none).
    indents: HashMap<String, i32>,
    /// The left indent of the paragraph being read, in twips: its images
    /// share the width left beside it.
    para_indent: i32,
    /// Characters of text per language its runs set (`""` for none).
    languages: HashMap<String, usize>,
    /// Each paragraph style's tab stops (`""` for none).
    tab_stops: HashMap<String, Vec<Stop>>,
    /// The tab stops of the paragraph being read.
    para_stops: Vec<Stop>,
    /// Whether a tab in the middle of a line used the template's `tab`.
    tabs: bool,
    /// Each table style's cell margins (`""` for the default one).
    table_margins: HashMap<String, CellMargins>,
    /// The footnotes and endnotes parts.
    footnote_part: Notes,
    endnote_part: Notes,
    /// Notes brought over as `#footnote` (endnotes too: Typst has none).
    notes: usize,
}

/// A field (`w:fldChar` begin, instruction, separate, result, end).
#[derive(Debug, Default)]
struct Field {
    instr: String,
    /// Past `separate`: what follows is the field's last computed result.
    result: bool,
    /// The result is left out: a table of contents (replaced by an outline).
    hide: bool,
    /// A caption's number (`SEQ Figure`).
    seq: bool,
}

/// Attribute that marks a heading Word doesn't number while others are
/// numbered; turned into `#heading(numbering: none)` once the whole
/// document has been read.
const UNNUMBERED: &str = "mycelUnnumbered";

impl Context {
    fn new(
        rels: HashMap<String, Rel>,
        styles: Styles,
        numbering: Numbering,
        text_width_emu: u64,
        pages: Vec<Page>,
        lines: HashMap<String, Lines>,
        indents: HashMap<String, i32>,
    ) -> Self {
        Self {
            indents,
            tab_stops: HashMap::new(),
            para_stops: Vec::new(),
            tabs: false,
            table_margins: HashMap::new(),
            footnote_part: Notes::default(),
            endnote_part: Notes::default(),
            notes: 0,
            para_indent: 0,
            languages: HashMap::new(),
            pages,
            section: 0,
            lines,
            cells: 0,
            default_tab: 720,
            rels,
            styles,
            numbering,
            text_width_emu,
            counters: HashMap::new(),
            images: Vec::new(),
            footnotes: 0,
            comments: 0,
            missing_images: 0,
            fields: Vec::new(),
            numbered_headings: false,
            deepest_heading: 0,
            body_text: HashMap::new(),
        }
    }

    /// Converts the document's body.
    fn body(&mut self, body: &Element) -> Vec<Node> {
        let mut blocks = self.blocks(body);
        mark_unnumbered(&mut blocks, self.numbered_headings);
        // The template sets the last section's page; an earlier first
        // section (a cover) sets its own.
        if let (Some(first), Some(last)) = (self.pages.first(), self.pages.last())
            && !first.changed_args(last).is_empty()
            && let Some(change) = first.change_from(last)
        {
            blocks.insert(0, Node::new(kind::RAW_TYPST).attr("source", change));
        }
        blocks
    }

    /// A section ends with this paragraph: the next one's page, where it
    /// differs.
    fn section_break(&mut self) -> Option<Node> {
        self.section += 1;
        let (previous, next) = (self.pages.get(self.section - 1)?, self.pages.get(self.section)?);
        let change = next.change_from(previous)?;
        Some(Node::new(kind::RAW_TYPST).attr("source", change))
    }

    /// Whether text here is inside a hidden field result.
    fn hidden(&self) -> bool {
        self.fields.iter().any(|f| f.result && f.hide)
    }

    /// A field's `separate`: what its instruction asks for starts here.
    fn separate(&mut self, para: &mut Para) {
        let outer_hidden = self.hidden();
        let Some(field) = self.fields.last_mut() else { return };
        field.result = true;
        let mut words = field.instr.split_whitespace();
        match words.next() {
            Some("TOC") => {
                let outline = outline_for(&field.instr);
                field.hide = outline.is_some();
                if let Some(source) = outline.filter(|_| !outer_hidden) {
                    para.block(Node::new(kind::RAW_TYPST).attr("source", source));
                }
            }
            // Page numbers count in place of Word's last result (a stale
            // page count on a cover or abstract).
            Some(name @ ("PAGE" | "NUMPAGES" | "SECTIONPAGES")) if !outer_hidden => {
                field.hide = true;
                let counter = if name == "PAGE" { "counter(page).display()" } else { "counter(page).final().first()" };
                para.raw_inline(&format!("#context {counter}"));
            }
            Some("SEQ") if !outer_hidden => {
                let name = words.next().unwrap_or("Figure").trim_matches('"').to_string();
                field.seq = true;
                para.caption = Some((name, Inlines::default()));
                para.in_number = true;
            }
            _ => {}
        }
    }

    /// A field's `end`.
    fn end_field(&mut self, para: &mut Para) {
        if self.fields.last().is_some_and(|f| !f.result) {
            // A field with no result part: what it asks for still applies.
            self.separate(para);
        }
        let Some(field) = self.fields.pop() else { return };
        if field.seq {
            para.in_number = false;
            para.after_number = true;
        }
    }

    /// Converts a container of paragraphs and tables (the body, a cell).
    fn blocks(&mut self, container: &Element) -> Vec<Node> {
        let mut pieces = Vec::new();
        self.collect(container, &mut pieces);
        self.group(pieces)
    }

    fn collect(&mut self, container: &Element, pieces: &mut Vec<Piece>) {
        for el in container.elements() {
            match el.name.as_str() {
                "p" => {
                    pieces.push(self.paragraph(el));
                    if el.child("pPr").and_then(|p| p.child("sectPr")).is_some() {
                        pieces.push(Piece::Blocks(None, self.section_break().into_iter().collect()));
                    }
                }
                "tbl" => pieces.push(self.table(el).map_or(Piece::Blocks(None, Vec::new()), Piece::Table)),
                // Content controls and tracked insertions wrap ordinary blocks.
                "sdt" => {
                    if let Some(content) = el.child("sdtContent") {
                        self.collect(content, pieces);
                    }
                }
                "ins" | "customXml" => self.collect(el, pieces),
                _ => {}
            }
        }
    }

    /// Groups list items into (nested) lists, neighbouring quote or code
    /// paragraphs into one block, and captions with their image or table
    /// into a figure.
    fn group(&mut self, pieces: Vec<Piece>) -> Vec<Node> {
        let mut out: Vec<Node> = Vec::new();
        // By now the whole body has been read: its text style is known.
        let body_indent = self.body_indent();
        let mut lists = ListBuilder::default();
        let mut last_role = None;
        // A caption waiting for the image or table after it.
        let mut pending: Option<Caption> = None;
        // Empty paragraphs not yet placed: how many, and their height in
        // points. A run of them spaces a page out (a cover page); a lone
        // one between paragraphs is left out, as the paragraph spacing
        // stands in for it.
        let (mut blanks, mut space) = (0, 0.0);
        // Whether what comes next starts a page: the document's start, or
        // after a page or section break. Word keeps space there, which
        // Typst drops at the top of a page.
        let mut after_break = true;
        // Whether the empty paragraphs not yet placed start a page.
        let mut blanks_on_top = false;
        for piece in pieces {
            if let Piece::Blank(height) = piece {
                // A caption may still be followed by its table.
                if pending.is_none() {
                    out.extend(lists.finish());
                    last_role = None;
                    if blanks == 0 {
                        blanks_on_top = after_break;
                    }
                    blanks += 1;
                    space += height;
                    after_break = false;
                }
                continue;
            }
            if blanks > 0 && !piece.is_empty() {
                // Space before a new page is lost in Word too. A lone empty
                // paragraph is too, unless it starts a page: paragraph
                // spacing stands in for it elsewhere, but not below a
                // paragraph that sets its own space after.
                if (blanks > 1 || blanks_on_top || out.last().is_some_and(sets_below)) && !piece.starts_page() {
                    out.push(vertical_space(space));
                }
                (blanks, space) = (0, 0.0);
            }
            let starts_page = if piece.is_empty() { after_break } else { std::mem::replace(&mut after_break, piece.ends_page()) };
            let piece = match (pending.take(), unfold_heading(&mut out, piece, starts_page)) {
                (Some(caption), Piece::Table(table)) => {
                    out.push(figure(&caption, &table, true).unwrap_or(table));
                    last_role = None;
                    continue;
                }
                (Some(caption), Piece::Blocks(role, mut blocks))
                    if blocks.first().is_some_and(|b| b.kind == kind::IMAGE) =>
                {
                    let image = blocks.remove(0);
                    out.push(figure(&caption, &image, true).unwrap_or(image));
                    last_role = None;
                    Piece::Blocks(role, blocks)
                }
                // Empty paragraphs between a caption and its table.
                (Some(caption), Piece::Blocks(_, blocks)) if blocks.is_empty() => {
                    pending = Some(caption);
                    continue;
                }
                (Some(caption), piece) => {
                    settle(&mut out, caption);
                    piece
                }
                (None, piece) => piece,
            };
            match piece {
                Piece::Caption(caption) => {
                    out.extend(lists.finish());
                    last_role = None;
                    // Figure captions usually come below the picture, table
                    // captions above the table.
                    let below = figure_kind(&caption.name) != "table";
                    unpad_picture(out.last_mut().filter(|_| below));
                    match out.last_mut() {
                        Some(last) if below && is_figure_body(last) => {
                            if let Some(fig) = figure(&caption, last, false) {
                                *last = fig;
                            }
                        }
                        _ => pending = Some(caption),
                    }
                }
                Piece::Table(table) => {
                    out.extend(lists.finish());
                    out.push(table);
                    last_role = None;
                }
                Piece::Item(id, level, blocks) => {
                    let (ordered, start) = self.numbering.level(&id, level);
                    let count = self.counters.entry((id.clone(), level)).or_insert(0);
                    let number = start + *count;
                    *count += 1;
                    // A shallower item restarts the deeper levels below it.
                    self.counters.retain(|(i, l), _| i != &id || *l <= level);
                    lists.push(level, ordered, number, blocks);
                    last_role = None;
                }
                Piece::Blocks(role, blocks) => {
                    let role = Self::settle_indent(role, body_indent);
                    out.extend(lists.finish());
                    if blocks.is_empty() {
                        last_role = None;
                        continue;
                    }
                    place(&mut out, role, last_role, blocks);
                    last_role = role;
                }
                // Handled above.
                Piece::Blank(_) | Piece::Heading(..) => {}
            }
        }
        out.extend(lists.finish());
        if let Some(caption) = pending {
            settle(&mut out, caption);
        }
        tidy(out)
    }

    fn paragraph(&mut self, p: &Element) -> Piece {
        let ppr = p.child("pPr");
        let style = ppr.and_then(|p| p.child("pStyle")).and_then(|s| s.attr("val"));
        let (style_role, style_num) = style.map_or_default(|s| self.styles.get(s));
        let outline = ppr
            .and_then(|p| p.child("outlineLvl"))
            .and_then(|o| o.attr("val")?.parse::<u8>().ok())
            .filter(|l| *l < 6)
            .map(|l| Role::Heading(l + 1));
        let role = outline.or(style_role);
        let numbering = ppr.and_then(num_pr).or(style_num).filter(|(id, _)| id != "0");

        self.para_indent = if self.cells > 0 { 0 } else { self.indent(style, ppr).max(0) };
        self.para_stops = self.tab_stops.get(style.unwrap_or_default()).or_else(|| self.tab_stops.get("")).cloned().unwrap_or_default();
        template::apply_tabs(&mut self.para_stops, ppr.and_then(|p| p.child("tabs")));
        let mut para = Para::default();
        let was_hidden = self.hidden();
        self.runs(p, &[], &mut para);
        let blank = para.is_empty() && !was_hidden && !self.hidden() && numbering.is_none();
        if blank && self.cells == 0 && matches!(role, None | Some(Role::Quote)) {
            return Piece::Blank(self.blank(style, ppr));
        }
        if let Some((name, text)) = para.caption.take() {
            let separator = std::mem::take(&mut para.separator);
            let original = para.finish(None);
            return Piece::Caption(Caption { name, text: text.finish(), original, separator });
        }
        match role {
            Some(Role::Code) => {
                // Code keeps its indentation; marks don't apply.
                let text = para.inlines.raw_text();
                let blocks = vec![Node::new(kind::PARAGRAPH).with(vec![Node::text(text, Vec::new())])];
                Piece::Blocks(role, blocks)
            }
            // A heading style's list is its numbering, not a list.
            Some(Role::Heading(level)) => {
                self.numbered_headings |= numbering.is_some();
                self.deepest_heading = self.deepest_heading.max(level);
                let mut blocks = para.finish(Some(level));
                if numbering.is_none() {
                    for heading in blocks.iter_mut().filter(|b| b.kind == kind::HEADING) {
                        heading.attrs.insert(UNNUMBERED.into(), true.into());
                    }
                }
                let before = self.style_lines(style).with(ppr.and_then(|p| p.child("spacing"))).before();
                Piece::Heading(level, before, blocks)
            }
            _ => {
                if role.is_none() && numbering.is_none() {
                    *self.body_text.entry(style.unwrap_or_default().to_string()).or_default() += para.inlines.raw_text().len();
                }
                let tabs = para.leading_tabs;
                let blocks = para.finish(None);
                // A page break can't sit inside a wrapper; a table cell's
                // layout is the table's business.
                let breaks = self.cells > 0 || blocks.iter().any(|b| b.kind == kind::RAW_TYPST);
                match numbering {
                    Some((id, level)) => Piece::Item(id, level, blocks),
                    None if role.is_none() && !breaks => {
                        let picture = blocks.iter().any(|b| b.kind == kind::IMAGE);
                        let taller = self.taller(style, ppr, p);
                        Piece::Blocks(Some(self.layout(style, ppr, tabs, picture, taller)), blocks)
                    },
                    None => Piece::Blocks(role, blocks),
                }
            }
        }
    }

    /// The height an empty paragraph of `style` takes, with the spacing its
    /// own properties set.
    fn blank(&self, style: Option<&str>, ppr: Option<&Element>) -> f64 {
        self.style_lines(style).with(ppr.and_then(|p| p.child("spacing"))).height()
    }

    /// How much taller than its text the paragraph's line is, in points:
    /// Word makes the line as tall as the paragraph mark's size (a cover
    /// title's 24pt mark under 11pt placeholder text).
    fn taller(&self, style: Option<&str>, ppr: Option<&Element>, p: &Element) -> f64 {
        let lines = self.style_lines(style);
        let Some(mark) = tables::size(ppr.and_then(|p| p.child("rPr"))) else { return 0.0 };
        let text = tables::run_sizes(p).into_iter().map(|size| size.unwrap_or(lines.size())).fold(0.0, f64::max);
        if text == 0.0 { 0.0 } else { (mark - text).max(0.0) * lines.em() }
    }

    fn style_lines(&self, style: Option<&str>) -> Lines {
        self.lines.get(style.unwrap_or_default()).or_else(|| self.lines.get("")).copied().unwrap_or_default()
    }

    /// A plain paragraph's layout: its alignment, the indent its leading
    /// tabs give it, its line and paragraph spacing and its left indent.
    /// An indented paragraph holding a `picture` is padded: a picture isn't
    /// a paragraph, so the template's indent doesn't reach it (a captioned
    /// one leaves for its figure). A line `extra` points taller (its
    /// paragraph mark's size) takes more space above and below.
    fn layout(&self, style: Option<&str>, ppr: Option<&Element>, tabs: u8, picture: bool, extra: f64) -> Role {
        let lines = self.style_lines(style);
        let own = lines.with(ppr.and_then(|p| p.child("spacing")));
        let decipoints = |pt: f64| {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a spacing in points, rounded")]
            let d = (pt * 10.0).round().max(0.0) as u32;
            d
        };
        let changed = |own: f64, style: f64| (decipoints(own) != decipoints(style)).then(|| decipoints(own));
        let indent = self.indent(style, ppr);
        let set = ParSet {
            leading: changed(own.leading(), lines.leading()),
            spacing: changed(own.spacing(), lines.spacing()),
            indent: Some(indent),
            above: changed(own.before(), lines.before()).map(|_| decipoints(own.before() + lines.after() + own.leading())),
            below: changed(own.after(), lines.after()).map(|_| decipoints(own.after() + lines.before() + own.leading())),
            taller: (extra > 0.0).then(|| (decipoints(extra * ABOVE), decipoints(extra * (1.0 - ABOVE)))),
        };
        let align = match ppr.and_then(|p| p.child("jc")).and_then(|j| j.attr("val")) {
            Some("center") => Some("center"),
            Some("right" | "end") => Some("end"),
            _ => None,
        };
        match (align, tabs) {
            (Some(align), _) => Role::Aligned(align, Some(set)),
            // The tabs take the text at least as far as the indent; inside
            // the `#pad` the paragraph has none of its own.
            (None, 1..) => {
                let at = self.tab_indent(ppr, tabs).max(u64::try_from(indent).unwrap_or(0));
                Role::Indented(at, Some(ParSet { indent: Some(0), ..set }))
            }
            (None, 0) if picture && indent > 0 => {
                Role::Indented(u64::try_from(indent).unwrap_or(0), Some(ParSet { indent: Some(0), ..set }))
            }
            (None, 0) => Role::Spaced(set),
        }
    }

    /// A paragraph's left indent in twips: its own, else its style's.
    fn indent(&self, style: Option<&str>, ppr: Option<&Element>) -> i32 {
        ppr.and_then(|p| p.child("ind"))
            .and_then(template::left_indent)
            .or_else(|| self.indents.get(style.unwrap_or_default()).or_else(|| self.indents.get("")).copied())
            .unwrap_or(0)
    }

    /// The body text style's left indent in twips, which the template
    /// gives every paragraph.
    fn body_indent(&self) -> i32 {
        let style = self.body_style().unwrap_or_default();
        self.indents.get(style).or_else(|| self.indents.get("")).copied().unwrap_or(0)
    }

    /// A paragraph's layout once the body text's indent is known: its
    /// indent is kept where it differs, and where its wrapper sets something
    /// else under an indented body (that `set par` makes a single line in a
    /// `#block` a paragraph, which takes the indent); a `#block` left with
    /// nothing to set goes.
    fn settle_indent(role: Option<Role>, body: i32) -> Option<Role> {
        let settle = |set: Option<ParSet>| {
            let set = set?;
            let rest = ParSet { indent: None, ..set };
            match set.indent {
                Some(indent) if indent == body && rest.is_empty() => None,
                Some(indent) if indent == body && body == 0 => Some(rest),
                _ => Some(set),
            }
        };
        match role? {
            Role::Aligned(align, set) => Some(Role::Aligned(align, settle(set))),
            Role::Indented(at, set) => Some(Role::Indented(at, settle(set))),
            Role::Spaced(set) => settle(Some(set)).map(Role::Spaced),
            role => Some(role),
        }
    }

    /// Where `tabs` leading tabs take the text, in twips: to the
    /// paragraph's tab stops, then to the document's default ones.
    fn tab_indent(&self, ppr: Option<&Element>, tabs: u8) -> u64 {
        let mut stops: Vec<u64> = ppr
            .and_then(|p| p.child("tabs"))
            .into_iter()
            .flat_map(Element::elements)
            .filter(|tab| tab.name == "tab" && tab.attr("val") != Some("clear"))
            .filter_map(|tab| u64::try_from(tab.attr("pos")?.parse::<i64>().ok()?).ok())
            .collect();
        stops.sort_unstable();
        let step = self.default_tab.max(1);
        let mut at = 0;
        for _ in 0..tabs {
            at = stops.iter().copied().find(|stop| *stop > at).unwrap_or((at / step + 1) * step);
        }
        at
    }

    /// The language most of the text is in (`en-GB`), from the runs that
    /// set one; `None` when most set none (the style's then holds).
    fn text_language(&self) -> Option<&str> {
        let (language, _) = self.languages.iter().max_by_key(|(language, chars)| (**chars, std::cmp::Reverse(*language)))?;
        (!language.is_empty()).then_some(language.as_str())
    }

    /// The paragraph style holding the most body text; `None` for the
    /// default one (paragraphs without a style).
    fn body_style(&self) -> Option<&str> {
        let (style, _) = self.body_text.iter().max_by_key(|(style, chars)| (**chars, std::cmp::Reverse(*style)))?;
        (!style.is_empty()).then_some(style.as_str())
    }

    /// Walks a paragraph's runs (and what wraps them: links, fields, tracked
    /// insertions) into `para`.
    fn runs(&mut self, el: &Element, marks: &[Mark], para: &mut Para) {
        for child in el.elements() {
            match child.name.as_str() {
                "r" => self.run(child, marks, para),
                "hyperlink" => {
                    let href = child
                        .attr("id")
                        .and_then(|id| self.rels.get(id))
                        .filter(|rel| rel.external)
                        .map(|rel| rel.target.clone());
                    match href {
                        Some(href) => {
                            let mut inner = marks.to_vec();
                            inner.insert(0, link(&href));
                            self.runs(child, &inner, para);
                        }
                        None => self.runs(child, marks, para),
                    }
                }
                "fldSimple" => {
                    let instr = child.attr("instr").unwrap_or_default().to_string();
                    self.fields.push(Field { instr, ..Field::default() });
                    self.separate(para);
                    self.runs(child, marks, para);
                    self.end_field(para);
                }
                "ins" | "smartTag" | "customXml" => self.runs(child, marks, para),
                "sdt" => {
                    if let Some(content) = child.child("sdtContent") {
                        self.runs(content, marks, para);
                    }
                }
                "commentRangeStart" => self.comments += 1,
                // `del` (tracked deletions), bookmarks, proofing marks.
                _ => {}
            }
        }
    }

    fn run(&mut self, r: &Element, outer: &[Mark], para: &mut Para) {
        let mut marks = outer.to_vec();
        let language = r.child("rPr").and_then(|p| p.child("lang")).and_then(|l| l.attr("val"));
        if let Some(rpr) = r.child("rPr") {
            let style = rpr.child("rStyle").and_then(|s| s.attr("val"));
            for m in style.and_then(|s| self.styles.chars.get(s)).into_iter().flatten() {
                set(&mut marks, m.clone());
            }
            run_marks(rpr, &mut marks);
        }
        for child in r.elements() {
            match child.name.as_str() {
                "fldChar" => match child.attr("fldCharType") {
                    Some("begin") => self.fields.push(Field::default()),
                    Some("separate") => self.separate(para),
                    Some("end") => self.end_field(para),
                    _ => {}
                },
                "instrText" => {
                    if let Some(field) = self.fields.last_mut().filter(|f| !f.result) {
                        field.instr.push_str(&child.text());
                    }
                }
                // A table of contents' stale entries, replaced by an outline.
                _ if self.hidden() => {}
                "t" => {
                    let text = child.text();
                    *self.languages.entry(language.unwrap_or_default().to_string()).or_default() += text.len();
                    para.text(&text, &marks);
                }
                // Tabs before any text push the paragraph to a tab stop.
                "tab" if para.inlines.is_blank() && para.blocks.is_empty() && para.caption.is_none() => para.leading_tabs = para.leading_tabs.saturating_add(1),
                // In a caption or a table cell, where stops mean little, a
                // space.
                "tab" if self.cells > 0 || para.caption.is_some() => para.text(" ", &marks),
                "tab" => {
                    let call = tab_call(&self.para_stops);
                    self.tabs |= call.starts_with("#tab(");
                    para.raw_inline(&call);
                }
                "noBreakHyphen" => para.text("\u{2011}", &marks),
                "softHyphen" => para.text("\u{ad}", &marks),
                "br" | "cr" => match child.attr("type") {
                    Some("page") => para.page_break(),
                    Some("column") => {}
                    _ => para.hard_break(),
                },
                "drawing" => {
                    if let Some(image) = self.drawing(child) {
                        para.image(image);
                    } else if let Some(content) = child.find("txbxContent") {
                        self.text_box(child, content, para);
                    }
                }
                "pict" | "object" => {
                    if let Some(image) = child.find("imagedata").and_then(|d| self.image(d.attr("id")?, None, None)) {
                        para.image(image);
                    } else if let Some(content) = child.find("txbxContent") {
                        self.text_box(child, content, para);
                    }
                }
                "AlternateContent" => {
                    // Prefer the fallback's picture; the choice is often a
                    // shape this crate can't read.
                    if let Some(drawing) = child.find("drawing")
                        && let Some(image) = self.drawing(drawing)
                    {
                        para.image(image);
                    } else if let Some(content) = child.find("txbxContent") {
                        self.text_box(child, content, para);
                    }
                }
                "footnoteReference" | "endnoteReference" => match self.note(child) {
                    Some(note) => para.raw_inline(&note),
                    None => self.footnotes += 1,
                },
                _ => {}
            }
        }
    }

    /// `#footnote[..]` for a `w:footnoteReference` or `w:endnoteReference`
    /// (Typst has no endnotes: they become footnotes). `None` when the note
    /// isn't there or holds nothing.
    fn note(&mut self, reference: &Element) -> Option<String> {
        let id = reference.attr("id")?;
        let part = if reference.name == "footnoteReference" { &self.footnote_part } else { &self.endnote_part };
        let note = part.notes.get(id)?.clone();
        let rels = std::mem::replace(&mut self.rels, part.rels.clone());
        let blocks = self.inner_blocks(&note);
        self.rels = rels;
        let body = markup(&blocks);
        if body.is_empty() {
            return None;
        }
        self.notes += 1;
        Some(format!("#footnote[{body}]"))
    }

    /// The blocks of something inside a paragraph (a note, a text box),
    /// read like a table cell's (no wrappers, no empty paragraphs); the
    /// paragraph it sits in goes on afterwards.
    fn inner_blocks(&mut self, container: &Element) -> Vec<Node> {
        let (indent, stops) = (self.para_indent, std::mem::take(&mut self.para_stops));
        self.cells += 1;
        let blocks = self.blocks(container);
        self.cells -= 1;
        (self.para_indent, self.para_stops) = (indent, stops);
        blocks
    }

    /// A text box's text (`content`, its `w:txbxContent`), as a block after
    /// its paragraph: Typst can't float it where Word does, but the words
    /// stay. Framed when the `shape` has a line.
    fn text_box(&mut self, shape: &Element, content: &Element, para: &mut Para) {
        let blocks = self.inner_blocks(content);
        if blocks.is_empty() {
            return;
        }
        // DrawingML's `a:ln` (none when it holds `a:noFill`), or VML's
        // `stroked`, which is on unless turned off.
        let line = match shape.find("ln") {
            Some(ln) => ln.child("noFill").is_none(),
            None => shape.find("shape").or_else(|| shape.find("rect")).is_some_and(|s| s.attr("stroked").is_none_or(|v| !matches!(v, "f" | "false"))),
        };
        let mut args = vec![serde_json::json!({ "name": "inset", "value": "(x: 0.25cm, y: 0.13cm)" })];
        if line {
            args.push(serde_json::json!({ "name": "stroke", "value": "0.75pt" }));
        }
        para.boxes.push(Node::new(kind::FUNCTION_BLOCK).attr("name", "block").attr("args", serde_json::Value::Array(args)).attr("hasBody", true).with(blocks));
    }

    /// The image block of a `w:drawing`, if it holds a picture.
    fn drawing(&mut self, drawing: &Element) -> Option<Node> {
        let blip = drawing.find("blip")?;
        let id = blip.attr("embed")?;
        let width = drawing.find("extent").and_then(|e| e.attr("cx")?.parse::<u64>().ok());
        let alt = drawing
            .find("docPr")
            .and_then(|d| d.attr("descr").filter(|a| !a.trim().is_empty()))
            .map(str::trim)
            .map(String::from);
        let image = self.image(id, width, alt)?;
        // `a:xfrm rot`, in 60000ths of a degree clockwise; the extent is the
        // picture's size before it turns.
        let degrees = drawing.find("xfrm").and_then(|x| x.attr("rot")?.parse::<i64>().ok()).map_or(0, |rot| rot / 60_000);
        if degrees.rem_euclid(360) == 0 {
            return Some(image);
        }
        // A share of the width would be taken of the turned box: give the
        // picture its own width.
        let image = match width {
            Some(width) => image.attr("width", template::cm(width / EMU_PER_TWIP)),
            None => image,
        };
        let args = serde_json::json!([
            { "name": null, "value": format!("{degrees}deg") },
            { "name": "reflow", "value": "true" },
        ]);
        Some(Node::new(kind::FUNCTION_BLOCK).attr("name", "rotate").attr("args", args).attr("hasBody", true).with(vec![image]))
    }

    /// An image block for the relationship `id`, with its width (in EMUs)
    /// as a share of the text width.
    fn image(&mut self, id: &str, width: Option<u64>, alt: Option<String>) -> Option<Node> {
        let rel = self.rels.get(id).filter(|r| !r.external)?;
        let target = rel.target.clone();
        if !self.images.contains(&target) {
            self.images.push(target.clone());
        }
        let mut node = Node::new(kind::IMAGE).attr("src", target);
        if let Some(alt) = alt {
            node = node.attr("alt", alt);
        }
        if let Some(width) = width {
            // An indented paragraph's picture has the width beside the indent.
            let indent = u64::try_from(self.para_indent).unwrap_or(0) * EMU_PER_TWIP;
            let text = self.text_width_emu.saturating_sub(indent).max(1);
            let percent = (width * 100).div_ceil(text).min(100);
            if percent < 100 {
                node = node.attr("width", format!("{percent}%"));
            }
        }
        Some(node)
    }

    fn table(&mut self, tbl: &Element) -> Option<Node> {
        let mut rows = Vec::new();
        let mut header = 0;
        self.cells += 1;
        for tr in tbl.elements().filter(|e| e.name == "tr") {
            let is_header = tr.child("trPr").and_then(|p| p.child("tblHeader")).is_some();
            if is_header && header == rows.len() {
                header += 1;
            }
            let cells = tr
                .elements()
                .filter(|e| e.name == "tc")
                .map(|tc| {
                    let pr = tc.child("tcPr");
                    let colspan = pr.and_then(|p| p.child("gridSpan")).and_then(|g| g.attr("val")?.parse().ok());
                    // A vertically merged cell's continuation is left empty.
                    let continued = pr
                        .and_then(|p| p.child("vMerge"))
                        .is_some_and(|v| v.attr("val").is_none_or(|v| v == "continue"));
                    let blocks = if continued { Vec::new() } else { self.blocks(tc) };
                    Cell { blocks, colspan: colspan.unwrap_or(1) }
                })
                .collect();
            rows.push(cells);
        }
        self.cells -= 1;
        let normal = self.style_lines(None);
        let body = tables::Body { size: normal.size(), leading: normal.leading() / normal.size().max(1.0) };
        let look = tables::look(tbl, &self.table_margins, body);
        let table = table(&rows, header, &look.columns, &look.args)?;
        // Its text size and indent go around it, so it stays a table.
        let size = look.size.map(|size| Node::new(kind::RAW_TYPST).attr("source", format!("#set text(size: {})", template::points(size))));
        let (name, args) = match (tables::place(&look), &size) {
            (Some(place), _) => place,
            (None, Some(_)) => ("block", serde_json::json!([])),
            (None, None) => return Some(table),
        };
        Some(Node::new(kind::FUNCTION_BLOCK).attr("name", name).attr("args", args).attr("hasBody", true).with(size.into_iter().chain([table]).collect()))
    }
}

/// Applies a run's properties (`w:rPr`) to `marks`: a property turns its
/// mark on, or off when its value says so (`<w:b w:val="0"/>` over a bold
/// character style).
fn run_marks(rpr: &Element, marks: &mut Vec<Mark>) {
    let toggles = [
        ("b", mark::BOLD),
        ("i", mark::ITALIC),
        ("u", mark::UNDERLINE),
        ("strike", mark::STRIKE),
        ("dstrike", mark::STRIKE),
        ("smallCaps", mark::SMALLCAPS),
    ];
    for (property, name) in toggles {
        let Some(el) = rpr.child(property) else { continue };
        let on = el.attr("val").is_none_or(|v| !matches!(v, "0" | "false" | "off" | "none"));
        if on {
            set(marks, plain(name));
        } else {
            marks.retain(|m| m.kind != name);
        }
    }
    if let Some(color) = rpr.child("color").and_then(|c| c.attr("val")).filter(|c| is_hex_color(c) && *c != "000000")
    {
        let mut attrs = Map::new();
        attrs.insert("color".into(), format!("rgb(\"#{}\")", color.to_ascii_lowercase()).into());
        set(marks, Mark { kind: mark::COLOR.into(), attrs });
    }
    if let Some(fill) = rpr.child("highlight").and_then(|h| h.attr("val")).filter(|v| *v != "none") {
        let mut attrs = Map::new();
        if let Some(fill) = highlight_fill(fill) {
            attrs.insert("fill".into(), fill.into());
        }
        set(marks, Mark { kind: mark::HIGHLIGHT.into(), attrs });
    }
    match rpr.child("vertAlign").and_then(|v| v.attr("val")) {
        Some("superscript") => set(marks, plain(mark::SUPER)),
        Some("subscript") => set(marks, plain(mark::SUB)),
        _ => {}
    }
}

/// Adds `mark`, replacing one of the same kind.
fn set(marks: &mut Vec<Mark>, mark: Mark) {
    match marks.iter_mut().find(|m| m.kind == mark.kind) {
        Some(existing) => *existing = mark,
        None => marks.push(mark),
    }
}

/// Whether a character style's name marks code (Word's "HTML Code",
/// LibreOffice's "Source Text", pandoc's "Verbatim Char").
fn is_code_style(name: &str) -> bool {
    name.contains("code") || matches!(name, "source text" | "verbatim char" | "html typewriter")
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A Typst color for one of Word's highlight names; `None` for yellow, the
/// default fill of `#highlight`.
fn highlight_fill(name: &str) -> Option<String> {
    let typst = match name {
        "green" => "lime",
        "cyan" => "aqua",
        "magenta" => "fuchsia",
        "blue" => "blue",
        "red" => "red",
        "darkBlue" => "navy",
        "darkCyan" => "teal",
        "darkGreen" => "green",
        "darkMagenta" => "purple",
        "darkRed" => "maroon",
        "darkYellow" => "olive",
        "lightGray" => "silver",
        "darkGray" => "gray",
        "black" => "black",
        "white" => "white",
        _ => return None,
    };
    Some(typst.to_string())
}

/// A paragraph being read: its text, images it holds, and a page break.
#[derive(Debug, Default)]
struct Para {
    inlines: Inlines,
    /// Blocks finished so far: text before an image, then the image.
    blocks: Vec<Node>,
    /// A page break after the paragraph's text (one before it is a block).
    page_break: bool,
    /// A caption's number field (`SEQ Figure`): its name, and the text after
    /// the number, without the label (`Figure 1: `).
    caption: Option<(String, Inlines)>,
    /// Right after a caption's number: the separator (`: `) is dropped from
    /// the caption text.
    after_number: bool,
    /// What [`Para::after_number`] dropped.
    separator: String,
    /// Inside a caption's number: kept in the paragraph, not the caption.
    in_number: bool,
    /// Text boxes anchored in it, to follow its text.
    boxes: Vec<Node>,
    /// Tabs before any text.
    leading_tabs: u8,
}

impl Para {
    fn text(&mut self, text: &str, marks: &[Mark]) {
        self.inlines.text(text, marks);
        if self.in_number {
            return;
        }
        if let Some((_, caption)) = self.caption.as_mut() {
            let text = if self.after_number {
                let rest = text.trim_start_matches(|c: char| c.is_whitespace() || ":.-–—".contains(c));
                self.after_number = rest.is_empty();
                for c in text[..text.len() - rest.len()].chars() {
                    if !c.is_whitespace() {
                        self.separator.push(c);
                    } else if !self.separator.ends_with(' ') {
                        self.separator.push(' ');
                    }
                }
                rest
            } else {
                text
            };
            caption.text(text, marks);
        }
    }

    /// Appends inline Typst code (not in a caption's text).
    fn raw_inline(&mut self, source: &str) {
        self.inlines.raw(source);
    }

    fn hard_break(&mut self) {
        self.inlines.hard_break();
        if let Some((_, caption)) = self.caption.as_mut() {
            caption.hard_break();
        }
    }

    /// A block inside the paragraph (an image, an outline): the text before
    /// it becomes its own paragraph.
    fn block(&mut self, block: Node) {
        let before = std::mem::take(&mut self.inlines);
        if !before.is_blank() {
            self.blocks.push(Node::new(kind::PARAGRAPH).with(before.finish()));
        }
        self.blocks.push(block);
    }

    fn image(&mut self, image: Node) {
        self.block(image);
    }

    /// Nothing written in it: an empty line.
    fn is_empty(&self) -> bool {
        self.inlines.is_blank() && self.blocks.is_empty() && self.boxes.is_empty() && !self.page_break && self.caption.is_none()
    }

    /// A page break: before the text when none came yet (Word puts one at
    /// the start of a heading to start it on a new page), else after it.
    fn page_break(&mut self) {
        if self.inlines.is_blank() {
            self.block(Node::new(kind::RAW_TYPST).attr("source", "#pagebreak(weak: true)"));
        } else {
            self.page_break = true;
        }
    }

    /// The paragraph's blocks; the text is a heading of `heading` level.
    fn finish(mut self, heading: Option<u8>) -> Vec<Node> {
        // A tab at the end of a line moves nothing after it.
        self.inlines.trim_trailing_raw(|source| source.starts_with("#tab(") || source == "#h(1fr)");
        if !self.inlines.is_blank() {
            let content = self.inlines.finish();
            self.blocks.push(match heading {
                Some(level) => Node::new(kind::HEADING).attr("level", level).with(content),
                None => Node::new(kind::PARAGRAPH).with(content),
            });
        }
        self.blocks.append(&mut self.boxes);
        if self.page_break {
            self.blocks.push(Node::new(kind::RAW_TYPST).attr("source", "#pagebreak(weak: true)"));
        }
        self.blocks
    }
}

/// Builds nested lists from items given with their level.
#[derive(Debug, Default)]
struct ListBuilder {
    /// Open lists, outermost first: `(ordered, first number, items)`.
    open: Vec<(bool, u64, Vec<Node>)>,
    /// Finished outermost lists (a bullet list followed by a numbered one).
    done: Vec<Node>,
}

impl ListBuilder {
    fn push(&mut self, level: u8, ordered: bool, number: u64, blocks: Vec<Node>) {
        let depth = usize::from(level) + 1;
        while self.open.len() > depth {
            self.close_one();
        }
        if self.open.len() == depth && self.open.last().is_some_and(|(o, _, _)| *o != ordered) {
            self.close_one();
        }
        while self.open.len() < depth {
            self.open.push((ordered, number, Vec::new()));
        }
        if let Some((_, _, items)) = self.open.last_mut() {
            items.push(Node::new(kind::LIST_ITEM).with(blocks));
        }
    }

    /// Closes the innermost list into its parent's last item.
    fn close_one(&mut self) {
        let Some((ordered, start, items)) = self.open.pop() else { return };
        let node = list(ordered.then_some(start), items, false);
        match self.open.last_mut() {
            Some((_, _, parent)) => match parent.last_mut() {
                Some(item) => item.content.push(node),
                None => parent.push(Node::new(kind::LIST_ITEM).with(vec![Node::new(kind::PARAGRAPH), node])),
            },
            None => self.done.push(node),
        }
    }

    /// The finished lists, with everything closed.
    fn finish(&mut self) -> Vec<Node> {
        while !self.open.is_empty() {
            self.close_one();
        }
        std::mem::take(&mut self.done)
    }
}

/// A block's text, without marks.
fn plain_text(node: &Node) -> String {
    match &node.text {
        Some(text) => text.clone(),
        None if node.kind == kind::HARD_BREAK => "\n".into(),
        None => node.content.iter().map(plain_text).collect(),
    }
}

fn append_code(code: &mut Node, text: &str) {
    match code.content.first_mut().and_then(|t| t.text.as_mut()) {
        Some(existing) => {
            existing.push('\n');
            existing.push_str(text);
        }
        None => code.content = vec![Node::text(text, Vec::new())],
    }
}

/// A tab in the middle of a line, as Typst: up to the right margin when
/// every stop lines text up on its right (`Name⇥Page`), else the
/// template's `tab` to the stops (each as if it lined text up on its left).
fn tab_call(stops: &[Stop]) -> String {
    if !stops.is_empty() && stops.iter().all(|stop| stop.align == Align::Right) {
        return "#h(1fr)".into();
    }
    let at: Vec<String> = stops.iter().map(|stop| template::signed_cm(stop.pos)).collect();
    format!("#tab({})", at.join(", "))
}

/// Whether `node` can be a figure's body: an image or a table.
fn is_figure_body(node: &Node) -> bool {
    node.kind == kind::IMAGE || holds_table(node)
}

/// Whether `node` is a table, or a table in what sizes or places it.
fn holds_table(node: &Node) -> bool {
    table_source(node).is_some()
        || (node.kind == kind::FUNCTION_BLOCK && node.content.last().is_some_and(|last| table_source(last).is_some()))
}

/// A picture padded to its paragraph's indent becomes the bare picture,
/// for a caption to make a figure of: the template places figures.
fn unpad_picture(node: Option<&mut Node>) {
    if let Some(node) = node
        && let Some(picture) = padded_picture(node)
    {
        *node = picture;
    }
}

/// The picture a `#pad(..)[..]` holds when it holds nothing else (past its
/// `set par`).
fn padded_picture(node: &Node) -> Option<Node> {
    if node.kind != kind::FUNCTION_BLOCK || node.str_attr("name") != Some("pad") {
        return None;
    }
    let mut content = node.content.iter().filter(|n| n.kind != kind::RAW_TYPST);
    match (content.next(), content.next()) {
        (Some(picture), None) if picture.kind == kind::IMAGE => Some(picture.clone()),
        _ => None,
    }
}

fn raw_source(node: &Node) -> Option<&str> {
    (node.kind == kind::RAW_TYPST).then(|| node.attrs.get("source")?.as_str()).flatten()
}

/// Puts a caption that no block after it was paired with: around the image
/// or table before it, or as the paragraph it was.
fn settle(out: &mut Vec<Node>, caption: Caption) {
    if let Some(last) = out.last_mut()
        && let Some(fig) = figure(&caption, last, false)
    {
        *last = fig;
    } else {
        out.extend(caption.original);
    }
}

/// `#figure(..)[..]` around an image or table with its caption, above it
/// when `top`: the body stays a block of its own. `None` when `body` is
/// neither.
fn figure(caption: &Caption, body: &Node, top: bool) -> Option<Node> {
    let natural = match body.kind.as_str() {
        kind::IMAGE => "image",
        _ if holds_table(body) => "table",
        _ => return None,
    };
    let arg = |name: &str, value: String| serde_json::json!({ "name": name, "value": value });
    let mut args = Vec::new();
    let kind = figure_kind(&caption.name);
    if kind != natural {
        args.push(arg("kind", kind));
    }
    // Word's label as written: Typst would translate "Figure" into the
    // text's language.
    args.push(arg("supplement", format!("[{}]", sequence_name(&caption.name))));
    let text = markup(&[Node::new(kind::PARAGRAPH).with(caption.text.clone())]);
    let mut options = Vec::new();
    if top {
        options.push("position: top".to_string());
    }
    // Typst's own is `": "`. (A `-` first would start a list.)
    if caption.separator != ": " {
        options.push(format!("separator: [{}]", caption.separator.replace('-', "\\-")));
    }
    let caption = if options.is_empty() { format!("[{text}]") } else { format!("figure.caption({})[{text}]", options.join(", ")) };
    args.push(arg("caption", caption));
    Some(
        Node::new(kind::FUNCTION_BLOCK)
            .attr("name", "figure")
            .attr("args", serde_json::Value::Array(args))
            .attr("hasBody", true)
            .with(vec![body.clone()]),
    )
}

/// A caption sequence's name, safe to write as Typst markup and as a
/// string: letters and digits only.
fn sequence_name(name: &str) -> String {
    let clean: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    if clean.is_empty() { "Figure".into() } else { clean }
}

/// The Typst figure kind for a caption sequence: `image` for Word's
/// "Figure", `table` for its "Table", else the name as a custom kind
/// (`"picture"`, `"taulukko"`). Word numbers and lists each sequence on its
/// own, so a translated name stays a sequence of its own too.
fn figure_kind(name: &str) -> String {
    let name = sequence_name(name).to_lowercase();
    match name.as_str() {
        "figure" => "image".into(),
        "table" => "table".into(),
        _ => format!("\"{name}\""),
    }
}

/// The outline for a `TOC` field's instruction: of headings (`\o`, `\u`)
/// or of one caption sequence (`\c "Figure"`). `None` for one built from
/// other styles (`\t`), whose entries Typst can't select; its text stays.
fn outline_for(instr: &str) -> Option<String> {
    let words = field_words(instr);
    let switch = |s: &str| words.iter().position(|w| w == s);
    let value = |s: &str| switch(s).and_then(|i| words.get(i + 1)).filter(|v| !v.starts_with('\\'));
    if switch("\\t").is_some() {
        return None;
    }
    if let Some(name) = value("\\c") {
        return Some(format!("#outline(title: none, target: figure.where(kind: {}))", figure_kind(name)));
    }
    if switch("\\o").is_none() && switch("\\u").is_none() {
        return None;
    }
    // `\o "1-3"`: heading levels 1 to 3.
    let depth = value("\\o").and_then(|range| range.rsplit('-').next()?.trim().parse::<u8>().ok());
    Some(match depth {
        Some(depth) => format!("#outline(title: none, depth: {depth})"),
        None => "#outline(title: none)".into(),
    })
}

/// A field instruction's words; a quoted word loses its quotes.
fn field_words(instr: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut chars = instr.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            words.push(chars.by_ref().take_while(|c| *c != '"').collect());
        } else {
            let mut word = String::new();
            while let Some(c) = chars.next_if(|c| !c.is_whitespace() && *c != '"') {
                word.push(c);
            }
            words.push(word);
        }
    }
    words
}

/// Drops the unnumbered mark from headings; when other headings are
/// numbered, such a heading becomes `#heading(numbering: none)`.
fn mark_unnumbered(blocks: &mut [Node], numbered: bool) {
    for block in blocks {
        if block.attrs.remove(UNNUMBERED).is_some() && numbered {
            let level = block.attrs.get("level").and_then(serde_json::Value::as_u64).unwrap_or(1);
            let text = markup(&[Node::new(kind::PARAGRAPH).with(std::mem::take(&mut block.content))]);
            *block = Node::new(kind::RAW_TYPST)
                .attr("source", format!("#heading(level: {level}, numbering: none)[{text}]"));
        }
        mark_unnumbered(&mut block.content, numbered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mycel_doc_model::to_typst;

    /// Heading 1 numbered through list 1, as Word's numbered heading
    /// templates do.
    const NUMBERED_HEADING: &str = r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
        <w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#;

    /// The Typst of `body` (`w:body` content) with the given `w:style`s and
    /// one image relationship, `rId1`.
    fn typst(styles: &str, body: &str) -> String {
        let styles = Styles::read(&parse(&format!("<w:styles>{styles}</w:styles>")).expect("styles parse"));
        let body = parse(&format!("<w:body>{body}</w:body>")).expect("body parses");
        let rel = Rel { target: "media/a.png".into(), external: false };
        let rels = HashMap::from([("rId1".to_string(), rel)]);
        let mut ctx = Context::new(rels, styles, Numbering::default(), DEFAULT_TEXT_TWIPS * EMU_PER_TWIP, Vec::new(), HashMap::new(), HashMap::new());
        to_typst(&Node::new(kind::DOC).with(ctx.body(&body))).expect("serializes").source
    }

    fn image_paragraph() -> &'static str {
        r#"<w:p><w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r></w:p>"#
    }

    /// A caption paragraph: `Figure 1: <text>` with the number as a field.
    fn caption(sequence: &str, text: &str) -> String {
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">{sequence} </w:t></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> SEQ {sequence} \* ARABIC </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:t xml:space="preserve">: {text}</w:t></w:r></w:p>"#
        )
    }

    #[test]
    fn a_heading_style_numbered_by_a_list_should_stay_a_heading() {
        let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Intro</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r><w:t>References</w:t></w:r></w:p>"#;
        assert_eq!(
            typst(NUMBERED_HEADING, body),
            "= Intro\n\n#heading(level: 1, numbering: none)[References]\n"
        );
    }

    #[test]
    fn headings_should_stay_plain_when_none_are_numbered() {
        let body = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Intro</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "= Intro\n");
    }

    #[test]
    fn a_caption_below_an_image_should_make_a_figure() {
        let body = format!("{}{}", image_paragraph(), caption("Figure", "A cat"));
        assert_eq!(typst("", &body), "#figure(supplement: [Figure], caption: [A cat])[\n  #image(\"media/a.png\")\n]\n");
    }

    #[test]
    fn a_caption_above_a_table_should_make_a_figure_with_the_caption_on_top() {
        let table = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let body = format!("{}<w:p/>{table}", caption("Table", "Sizes"));
        assert_eq!(
            typst("", &body),
            "#figure(supplement: [Table], caption: figure.caption(position: top)[Sizes])[\n  #table(\n    columns: 1,\n    inset: (x: 5.4pt, y: 0pt),\n    [x],\n  )\n]\n"
        );
    }

    #[test]
    fn a_caption_of_another_sequence_should_get_its_own_kind() {
        let body = format!("{}{}", image_paragraph(), caption("Picture", "A dog"));
        assert!(typst("", &body).starts_with("#figure(kind: \"picture\", supplement: [Picture], "));
    }

    #[test]
    fn a_caption_with_nothing_to_hold_should_stay_a_paragraph() {
        assert_eq!(typst("", &caption("Figure", "Alone")), "Figure 1: Alone\n");
    }

    #[test]
    fn a_table_of_contents_should_become_an_outline_without_its_entries() {
        let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC \o "1-2" \h</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Intro 1</w:t></w:r></w:p>
            <w:p><w:r><w:t>Methods 2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
            <w:p><w:r><w:t>After</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "#outline(title: none, depth: 2)\n\nAfter\n");
    }

    #[test]
    fn a_page_break_before_a_heading_should_come_before_it() {
        let body = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:br w:type="page"/></w:r><w:r><w:t>Next</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "#pagebreak(weak: true)\n\n= Next\n");
    }

    #[test]
    fn outline_for_should_follow_heading_levels() {
        assert_eq!(outline_for(r#"TOC \o "1-3" \h \z \u"#).as_deref(), Some("#outline(title: none, depth: 3)"));
    }

    #[test]
    fn outline_for_should_list_figures_of_a_caption_sequence() {
        assert_eq!(
            [r#"TOC \h \z \c "Figure""#, r#"TOC \h \z \c "Taulukko""#, r#"TOC \h \z \c "Picture""#]
                .map(|i| outline_for(i).unwrap_or_default()),
            [
                "#outline(title: none, target: figure.where(kind: image))",
                "#outline(title: none, target: figure.where(kind: \"taulukko\"))",
                "#outline(title: none, target: figure.where(kind: \"picture\"))",
            ]
        );
    }

    #[test]
    fn outline_for_should_keep_a_toc_of_styles() {
        assert_eq!(outline_for(r#"TOC \h \z \t "Appendix title;1" \c "Appendix""#), None);
    }

    fn para(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    #[test]
    fn empty_paragraphs_should_become_space_of_their_height() {
        // Two empty lines of Word's default 12pt, one with 12pt after.
        let body = format!(r#"{}<w:p/><w:p><w:pPr><w:spacing w:after="240"/></w:pPr></w:p>{}"#, para("A"), para("B"));
        assert_eq!(typst("", &body), "A\n\n#v(36pt)\n\nB\n");
    }

    #[test]
    fn empty_paragraphs_before_a_page_break_should_be_dropped() {
        let body = format!(r#"{}<w:p/><w:p/><w:p><w:r><w:br w:type="page"/></w:r></w:p>{}"#, para("A"), para("B"));
        assert_eq!(typst("", &body), "A\n\n#pagebreak(weak: true)\n\nB\n");
    }

    /// Like `typst`, with each style's line heights (`Sheet::lines`) known.
    fn typst_with_lines(styles: &str, body: &str) -> String {
        let sheet_styles = parse(&format!("<w:styles>{styles}</w:styles>")).expect("styles parse");
        let sheet = Sheet::new(Some(&sheet_styles), None, None);
        let (lines, indents) = (sheet.lines(), sheet.indents());
        let body = parse(&format!("<w:body>{body}</w:body>")).expect("body parses");
        let styles = Styles::read(&sheet_styles);
        let mut ctx = Context::new(picture_rels(), styles, Numbering::default(), DEFAULT_TEXT_TWIPS * EMU_PER_TWIP, Vec::new(), lines, indents);
        to_typst(&Node::new(kind::DOC).with(ctx.body(&body))).expect("serializes").source
    }

    #[test]
    fn a_heading_after_a_page_break_should_keep_its_space_above() {
        let styles = r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
            <w:pPr><w:spacing w:before="720"/></w:pPr></w:style>"#;
        let heading = |text: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
        let body = format!(r#"{}{}{}<w:p><w:r><w:br w:type="page"/></w:r></w:p>{}"#, para("A"), heading("One"), para("B"), heading("Two"));
        // Mid-page the template's spacing does it; after the break Typst
        // would drop it.
        assert_eq!(typst_with_lines(styles, &body), "A\n\n= One\n\nB\n\n#pagebreak(weak: true)\n\n#v(36pt)\n\n= Two\n");
    }

    #[test]
    fn a_lone_empty_paragraph_at_the_top_of_a_page_should_stay() {
        let body = format!(r#"{}<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p/>{}"#, para("A"), para("B"));
        assert_eq!(typst("", &body), "A\n\n#pagebreak(weak: true)\n\n#v(12pt)\n\nB\n");
    }

    #[test]
    fn a_lone_empty_paragraph_should_be_left_out() {
        let body = format!("{}<w:p/>{}", para("A"), para("B"));
        assert_eq!(typst("", &body), "A\n\nB\n");
    }

    #[test]
    fn centred_neighbours_should_share_one_align() {
        let centred = |text: &str| format!(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#);
        let body = format!("{}{}{}", centred("Title"), centred("Author"), para("Body"));
        assert_eq!(typst("", &body), "#align(center)[\n  Title\n\n  Author\n]\n\nBody\n");
    }

    /// A paragraph with these properties (`w:pPr` content) and `text`, after
    /// one tab when `tab`.
    fn with_props(props: &str, tab: bool, text: &str) -> String {
        let tab = if tab { "<w:r><w:tab/></w:r>" } else { "" };
        format!("<w:p><w:pPr>{props}</w:pPr>{tab}<w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    #[test]
    fn leading_tabs_should_indent_to_the_tab_stop() {
        let stop = r#"<w:tabs><w:tab w:val="left" w:pos="5216"/></w:tabs>"#;
        let body = format!("{}{}{}", with_props(stop, true, "Name"), with_props(stop, true, "Degree"), with_props("", true, "Default"));
        assert_eq!(typst("", &body), "#pad(left: 9.2cm)[\n  Name\n\n  Degree\n]\n\n#pad(left: 1.27cm)[\n  Default\n]\n");
    }

    #[test]
    fn neighbours_with_their_own_spacing_should_share_it() {
        let tight = r#"<w:spacing w:before="0" w:after="0"/>"#;
        let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
            <w:pPr><w:spacing w:before="240"/></w:pPr></w:style>"#;
        let sheet_styles = parse(&format!("<w:styles>{styles}</w:styles>")).expect("styles parse");
        let lines = Sheet::new(Some(&sheet_styles), None, None).lines();
        let body = parse(&format!(
            "<w:body>{}{}{}</w:body>",
            with_props(tight, false, "A"),
            with_props(tight, false, "B"),
            with_props(tight, false, "C")
        ))
        .expect("body parses");
        let styles = Styles::read(&sheet_styles);
        let mut ctx = Context::new(HashMap::new(), styles, Numbering::default(), DEFAULT_TEXT_TWIPS * EMU_PER_TWIP, Vec::new(), lines, Sheet::new(Some(&sheet_styles), None, None).indents());
        let typ = to_typst(&Node::new(kind::DOC).with(ctx.body(&body))).expect("serializes").source;
        assert_eq!(typ, "#block(above: 0pt)[\n  #set par(spacing: 0pt)\n\n  A\n\n  B\n\n  C\n]\n");
    }

    #[test]
    fn space_after_a_lone_paragraph_should_be_its_block_below() {
        let body = format!("{}{}", with_props(r#"<w:spacing w:after="600"/>"#, false, "A"), para("B"));
        assert_eq!(typst("", &body), "#block(below: 30pt)[\n  A\n]\n\nB\n");
    }

    #[test]
    fn placeholder_text_should_stay_grey() {
        let styles = r#"<w:style w:type="character" w:styleId="PlaceholderText"><w:name w:val="Placeholder Text"/>
            <w:rPr><w:color w:val="808080"/></w:rPr></w:style>"#;
        let body = r#"<w:p><w:r><w:rPr><w:rStyle w:val="PlaceholderText"/></w:rPr><w:t>Thesis title</w:t></w:r></w:p>"#;
        assert_eq!(typst(styles, body), "#text(rgb(\"#808080\"))[Thesis title]\n");
    }

    /// Normal with 12pt after, and "Body" on it indented 2608 twips (4.6cm), as a Word
    /// template's body text style.
    const INDENTED_BODY: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
        <w:pPr><w:spacing w:after="240"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:basedOn w:val="Normal"/>
        <w:pPr><w:ind w:left="2608"/></w:pPr></w:style>"#;

    fn body_para(props: &str, text: &str) -> String {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="Body"/>{props}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    }

    #[test]
    fn paragraphs_of_the_indented_body_style_should_be_left_plain() {
        let body = format!("{}{}", body_para("", "Most of the text"), body_para("", "is body text"));
        assert_eq!(typst_with_lines(INDENTED_BODY, &body), "Most of the text\n\nis body text\n");
    }

    #[test]
    fn a_paragraph_without_the_body_indent_should_set_its_own() {
        let body = format!("{}{}", body_para("", "Most of the text is body text"), para("Reference"));
        assert_eq!(
            typst_with_lines(INDENTED_BODY, &body),
            "Most of the text is body text\n\n#block[\n  #set par(first-line-indent: (amount: 0pt, all: true), hanging-indent: 0pt)\n\n  Reference\n]\n"
        );
    }

    #[test]
    fn a_body_paragraph_with_its_own_spacing_should_keep_the_indent_inside_its_block() {
        // Alone in a `#block` a line isn't a paragraph, so it would miss the
        // template's indent; the `set par` makes it one.
        let tight = r#"<w:spacing w:after="0"/>"#;
        let body = format!("{}{}{}", body_para(tight, "vlan 10"), body_para("", "name MANAGEMENT"), body_para("", "Most of the text"));
        assert_eq!(
            typst_with_lines(INDENTED_BODY, &body),
            "#block(below: 0pt)[\n  #set par(first-line-indent: (amount: 130.4pt, all: true), hanging-indent: 130.4pt)\n\n  vlan 10\n]\n\nname MANAGEMENT\n\nMost of the text\n"
        );
    }

    #[test]
    fn a_lone_empty_paragraph_below_one_with_its_own_space_after_should_stay() {
        // Word's gap there is the empty line; paragraph spacing doesn't stand in.
        let tight = r#"<w:spacing w:after="0"/>"#;
        let body = format!("{}<w:p><w:pPr>{tight}</w:pPr></w:p>{}", with_props(tight, false, "Heading"), with_props(tight, false, "Text"));
        let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>
            <w:pPr><w:spacing w:after="240"/></w:pPr></w:style>"#;
        assert_eq!(typst_with_lines(styles, &body), "#block(below: 0pt)[\n  Heading\n]\n\n#v(12pt)\n\n#block(below: 0pt)[\n  Text\n]\n");
    }

    #[test]
    fn a_turned_picture_should_be_rotated_with_its_own_width() {
        let body = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1080000" cy="2160000"/>
            <a:blip r:embed="rId1"/><a:xfrm rot="16200000"/></wp:inline></w:drawing></w:r></w:p>"#;
        assert_eq!(typst("", body), "#rotate(270deg, reflow: true)[\n  #image(\"media/a.png\", width: 3cm)\n]\n");
    }

    #[test]
    fn the_text_language_should_be_the_one_most_runs_set() {
        let styles = Styles::read(&parse("<w:styles/>").expect("styles parse"));
        let body = parse(
            r#"<w:body><w:p><w:r><w:rPr><w:lang w:val="en-GB"/></w:rPr><w:t>Most of the words are English</w:t></w:r>
            <w:r><w:rPr><w:lang w:val="fi-FI"/></w:rPr><w:t>vähän</w:t></w:r><w:r><w:t>none</w:t></w:r></w:p></w:body>"#,
        )
        .expect("body parses");
        let mut ctx = Context::new(HashMap::new(), styles, Numbering::default(), DEFAULT_TEXT_TWIPS * EMU_PER_TWIP, Vec::new(), HashMap::new(), HashMap::new());
        ctx.body(&body);
        assert_eq!(ctx.text_language(), Some("en-GB"));
    }

    /// `rId1`: the picture `media/a.png`.
    fn picture_rels() -> HashMap<String, Rel> {
        HashMap::from([("rId1".to_string(), Rel { target: "media/a.png".into(), external: false })])
    }

    /// A picture 6cm wide in a paragraph of `style`.
    fn picture_in(style: &str) -> String {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:drawing><wp:inline><wp:extent cx="2160000" cy="1080000"/>
            <a:blip r:embed="rId1"/></wp:inline></w:drawing></w:r></w:p>"#
        )
    }

    #[test]
    fn a_picture_in_an_indented_paragraph_should_be_padded_to_the_indent() {
        let body = format!("{}{}", body_para("", "Most of the text"), picture_in("Body"));
        assert_eq!(
            typst_with_lines(INDENTED_BODY, &body),
            "Most of the text\n\n#pad(left: 4.6cm)[\n  #set par(first-line-indent: (amount: 0pt, all: true), hanging-indent: 0pt)\n\n  #image(\"media/a.png\", width: 51%)\n]\n"
        );
    }

    #[test]
    fn a_captioned_picture_in_an_indented_paragraph_should_be_a_figure() {
        let body = format!("{}{}{}", body_para("", "Most of the text"), picture_in("Body"), caption("Figure", "A cat"));
        let typ = typst_with_lines(INDENTED_BODY, &body);
        assert!(typ.contains("[\n  #image(\"media/a.png\", width: 51%)\n]"), "{typ}");
    }

    #[test]
    fn a_caption_with_words_own_separator_should_keep_it() {
        let caption = caption("Figure", "A cat").replace(": A cat", " A cat");
        let typ = typst("", &format!("{}{caption}", image_paragraph()));
        assert!(typ.starts_with("#figure(supplement: [Figure], caption: figure.caption(separator: [ ])[A cat])"), "{typ}");
    }

    #[test]
    fn a_captioned_table_should_open_again_as_a_table_in_its_figure() {
        let table = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let typ = typst("", &format!("{}{table}", caption("Table", "Sizes")));
        let doc = mycel_doc_model::from_typst(&typ);
        let figure = &doc.content[0];
        assert_eq!((figure.kind.as_str(), figure.str_attr("name")), (kind::FUNCTION_BLOCK, Some("figure")));
        assert_eq!(figure.content[0].kind, kind::TABLE);
    }

    #[test]
    fn a_tab_in_a_line_should_move_to_the_paragraphs_stops() {
        let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="1134"/></w:tabs></w:pPr>
            <w:r><w:t>Year</w:t></w:r><w:r><w:tab/><w:t>2026</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "Year#tab(2cm)2026\n");
    }

    #[test]
    fn a_tab_to_a_right_stop_should_push_the_rest_to_the_margin() {
        let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="9000"/></w:tabs></w:pPr>
            <w:r><w:t>Name</w:t></w:r><w:r><w:tab/><w:t>Page</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "Name#h(1fr)Page\n");
    }

    #[test]
    fn a_paragraph_mark_bigger_than_its_text_should_make_the_line_taller() {
        let body = r#"<w:p><w:pPr><w:rPr><w:sz w:val="48"/></w:rPr></w:pPr><w:r><w:t>Thesis title</w:t></w:r></w:p><w:p><w:r><w:t>Name</w:t></w:r></w:p>"#;
        // 24pt over the default 10pt text: 14pt × 1.2 more line, 80% above.
        assert_eq!(typst("", body), "#block(inset: (top: 13.4pt, bottom: 3.4pt))[\n  Thesis title\n]\n\nName\n");
    }

    #[test]
    fn a_table_pulled_into_the_margin_should_be_padded_with_its_text_size() {
        let table = r#"<w:tbl><w:tblPr><w:tblInd w:w="-567" w:type="dxa"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        let typ = typst("", table);
        assert!(typ.starts_with("#pad(left: -1cm)[\n  #set text(size: 9pt)\n\n  #table("), "{typ}");
        assert_eq!(mycel_doc_model::from_typst(&typ).content[0].content.last().map(|n| n.kind.as_str()), Some(kind::TABLE));
    }

    /// `body` as Typst, with `notes` (`<w:footnote>`s) as the footnotes part.
    fn typst_with_notes(body: &str, notes: &str) -> String {
        let part = parse(&format!("<w:footnotes>{notes}</w:footnotes>")).expect("notes parse");
        let body = parse(&format!("<w:body>{body}</w:body>")).expect("body parses");
        let mut ctx = Context::new(HashMap::new(), Styles::default(), Numbering::default(), DEFAULT_TEXT_TWIPS * EMU_PER_TWIP, Vec::new(), HashMap::new(), HashMap::new());
        let notes = part.elements().filter(|n| n.attr("type").is_none()).filter_map(|n| Some((n.attr("id")?.to_string(), n.clone()))).collect();
        ctx.footnote_part = Notes { notes, rels: HashMap::new() };
        to_typst(&Node::new(kind::DOC).with(ctx.body(&body))).expect("serializes").source
    }

    const NOTES: &str = r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
        <w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> A </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>source</w:t></w:r><w:r><w:t>.</w:t></w:r></w:p></w:footnote>"#;

    #[test]
    fn a_footnote_reference_should_become_a_footnote_with_its_text() {
        let body = r#"<w:p><w:r><w:t>Claim</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> and more.</w:t></w:r></w:p>"#;
        let typ = typst_with_notes(body, NOTES);
        assert_eq!(typ, "Claim#footnote[A _source_.] and more.\n");
        // It opens again as the same paragraph, the note as inline code.
        assert_eq!(to_typst(&mycel_doc_model::from_typst(&typ)).expect("serializes").source, typ);
    }

    #[test]
    fn a_footnote_at_the_end_of_a_paragraph_should_stay() {
        let body = r#"<w:p><w:r><w:t>Claim.</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
        assert_eq!(typst_with_notes(body, NOTES), "Claim.#footnote[A _source_.]\n");
    }

    #[test]
    fn a_missing_footnote_should_be_counted_as_left_out() {
        let body = r#"<w:p><w:r><w:t>Claim.</w:t></w:r><w:r><w:footnoteReference w:id="7"/></w:r></w:p>"#;
        assert_eq!(typst_with_notes(body, NOTES), "Claim.\n");
    }

    #[test]
    fn a_text_box_should_follow_its_paragraph_framed_by_its_line() {
        let body = r#"<w:p><w:r><w:t xml:space="preserve">Before </w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wps:wsp>
            <wps:spPr><a:ln w="9525"><a:solidFill/></a:ln></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx>
            </wps:wsp></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>
            <w:r><w:t>after.</w:t></w:r></w:p>"#;
        assert_eq!(typst("", body), "Before after.\n\n#block(inset: (x: 0.25cm, y: 0.13cm), stroke: 0.75pt)[\n  Boxed\n]\n");
    }

    #[test]
    fn a_vml_text_box_without_a_line_should_be_unframed() {
        let body = r#"<w:p><w:r><w:pict><v:shape stroked="f"><v:textbox><w:txbxContent><w:p><w:r><w:t>Side note</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;
        assert_eq!(typst("", body), "#block(inset: (x: 0.25cm, y: 0.13cm))[\n  Side note\n]\n");
    }

    #[test]
    fn a_page_count_field_in_the_body_should_count_instead_of_its_stale_result() {
        let body = r#"<w:p><w:r><w:t xml:space="preserve">Pages: </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText> NUMPAGES \* Arabic </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>8</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
        assert_eq!(typst("", body), "Pages: #context counter(page).final().first()\n");
    }
}
