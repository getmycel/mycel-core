//! Block regions: where a source range's output sits on the rendered page.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::{Engine, PageRect};

/// A small page with a margin, so the text column doesn't start at zero.
const PAGE: &str = "#set page(width: 200pt, height: 300pt, margin: 20pt)\n#set text(size: 10pt)\n";

fn engine_with_doc(doc: &str) -> Engine {
    let mut engine = Engine::new();
    engine
        .world
        .set_file("/doc.typ", doc.as_bytes().to_vec())
        .expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    let output = engine.compile();
    assert!(output.ok, "{:?}", output.diagnostics);
    engine
}

/// The byte range of `needle` in `doc`.
fn range_of(doc: &str, needle: &str) -> (usize, usize) {
    let start = doc.find(needle).expect("needle in doc");
    (start, start + needle.len())
}

fn single(rects: &[Vec<PageRect>]) -> PageRect {
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].len(), 1, "{rects:?}");
    rects[0][0]
}

#[test]
fn regions_should_place_a_later_block_below_an_earlier_one() {
    let doc = "First paragraph.\n\n#rect(width: 50pt, height: 30pt)\n\nLast paragraph.";
    let engine = engine_with_doc(doc);

    let rects = engine.regions(
        "/doc.typ",
        &[range_of(doc, "First paragraph."), range_of(doc, "#rect(width: 50pt, height: 30pt)")],
        0.0,
    );

    assert!(rects[1][0].y > rects[0][0].y + rects[0][0].height - 0.01, "{rects:?}");
}

#[test]
fn regions_should_keep_the_pad_off_the_lines_above_and_below() {
    let doc = "#set par(spacing: 1pt)\nAbove it.\n\n#rect(width: 50pt, height: 20pt)\n\nBelow it.";
    let engine = engine_with_doc(doc);
    let ranges = [range_of(doc, "Above it."), range_of(doc, "#rect(width: 50pt, height: 20pt)"), range_of(doc, "Below it.")];

    let tight = engine.regions("/doc.typ", &ranges, 0.0);
    let padded = engine.regions("/doc.typ", &ranges, 3.0);

    let (above, rect, below) = (tight[0][0], padded[1][0], tight[2][0]);
    assert!(rect.y >= above.y + above.height, "{above:?} {rect:?}");
    assert!(rect.y + rect.height <= below.y, "{rect:?} {below:?}");
    assert!(rect.height > tight[1][0].height, "some pad is kept: {rect:?}");
}

#[test]
fn regions_should_crop_a_block_that_flows_into_the_next_column_once_per_column() {
    let doc = "#set page(columns: 2)\n#rect(width: 40pt, height: 120pt)\n\n#lorem(45)\n\n#rect(width: 40pt, height: 20pt)";
    let engine = engine_with_doc(doc);

    let rects = engine.regions("/doc.typ", &[range_of(doc, "#lorem(45)"), range_of(doc, "#rect(width: 40pt, height: 20pt)")], 0.0);

    let pieces: Vec<&PageRect> = rects[0].iter().filter(|r| r.page == 0).collect();
    assert_eq!(pieces.len(), 2, "{rects:?}");
    assert!(pieces.iter().all(|r| r.column && r.width < 90.0), "{pieces:?}");
    assert!(pieces[0].x < pieces[1].x, "left column first: {pieces:?}");
    assert!(pieces[0].y > 120.0, "below the shape above: {pieces:?}");
    let after = rects[1][0];
    assert!(after.y >= pieces[1].y + pieces[1].height, "the shape after isn't in it: {pieces:?} {after:?}");
}

#[test]
fn regions_should_cover_a_shape_drawn_by_a_call() {
    let doc = "Intro.\n\n#rect(width: 50pt, height: 30pt)\n\nOutro.";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#rect(width: 50pt, height: 30pt)")], 0.0));

    assert!((rect.height - 30.0).abs() < 1.5, "{rect:?}");
}

#[test]
fn regions_should_span_the_text_column_horizontally() {
    let doc = "A line of text that is long enough to wrap across the whole column width.\n\n#rect(width: 20pt, height: 10pt)";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#rect(width: 20pt, height: 10pt)")], 0.0));

    assert!(rect.x >= 19.0 && rect.width > 100.0, "{rect:?}");
}

#[test]
fn regions_should_be_empty_for_a_range_that_draws_nothing() {
    let doc = "#let x = 1\n\nText.";
    let engine = engine_with_doc(doc);

    let rects = engine.regions("/doc.typ", &[range_of(doc, "#let x = 1")], 0.0);

    assert_eq!(rects, vec![Vec::new()]);
}

#[test]
fn regions_should_return_one_rect_per_page_for_a_block_across_pages() {
    let doc = "#block[#for i in range(80) [Line #i \\ ]]";
    let engine = engine_with_doc(doc);

    let rects = engine.regions("/doc.typ", &[(0, doc.len())], 0.0);

    assert!(rects[0].len() >= 2 && rects[0][1].page == 1, "{rects:?}");
}

#[test]
fn regions_should_be_empty_before_anything_compiled() {
    let engine = Engine::new();

    assert_eq!(engine.regions("/doc.typ", &[(0, 3)], 0.0), vec![Vec::new()]);
}

#[test]
fn texts_should_give_a_heading_with_its_number() {
    let doc = "#set heading(numbering: \"1.1\")\n= Intro\n\n== Background\n\nText.";
    let engine = engine_with_doc(doc);

    let texts = engine.texts("/doc.typ", &[range_of(doc, "= Intro"), range_of(doc, "== Background")]);

    let shown: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(shown, ["1 Intro", "1.1 Background"]);
}

#[test]
fn texts_should_give_a_citation_as_the_style_formats_it() {
    let bib = "@book{knuth1984, author = {Knuth, Donald E.}, title = {The TeXbook}, year = {1984}}";
    let doc = "As @knuth1984 shows.\n\n#bibliography(\"refs.bib\", style: \"apa\")";
    let mut engine = Engine::new();
    engine.world.set_file("/refs.bib", bib.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    let output = engine.compile();
    assert!(output.ok, "{:?}", output.diagnostics);

    let texts = engine.texts("/doc.typ", &[range_of(doc, "@knuth1984")]);

    assert_eq!(texts[0].text, "(Knuth, 1984)");
}

#[test]
fn texts_should_report_the_style_of_a_heading() {
    let doc = "#show heading: set text(fill: rgb(\"#aa0000\"), size: 20pt)\n= Intro\n\nText.";
    let engine = engine_with_doc(doc);

    let style = engine.texts("/doc.typ", &[range_of(doc, "= Intro")])[0].style.clone().expect("a text run");

    assert_eq!((style.size.round(), style.weight, style.color.as_deref()), (20.0, 700, Some("#aa0000")));
}

#[test]
fn texts_should_skip_the_table_of_contents_copy_of_a_heading() {
    let doc = "#set heading(numbering: \"1.\")\n#outline()\n\n= Intro\n\nText.";
    let engine = engine_with_doc(doc);

    let texts = engine.texts("/doc.typ", &[range_of(doc, "= Intro")]);

    assert_eq!(texts[0].text, "1. Intro");
}

#[test]
fn texts_should_join_a_word_hyphenated_across_lines() {
    let doc = "#set par(justify: true)\n#set text(hyphenate: true, lang: \"en\")\n#block(width: 60pt)[Internationalization considerations]";
    let engine = engine_with_doc(doc);

    let text = &engine.texts("/doc.typ", &[(0, doc.len())])[0].text;

    assert!(text.contains("Internationalization"), "{text}");
}

#[test]
fn texts_should_include_a_number_a_show_rule_prints() {
    let doc = "#set heading(numbering: \"1.1\")\n#show heading: it => block[#counter(heading).display() #h(0.5em) #it.body]\n= Intro\n\n== Background\n";
    let engine = engine_with_doc(doc);

    let texts = engine.texts("/doc.typ", &[range_of(doc, "== Background")]);

    assert_eq!(texts[0].text, "1.1 Background");
}

#[test]
fn texts_should_give_a_figure_reference_as_printed() {
    let doc = "#figure(table(columns: 2)[a][b], caption: [Barriers]) <tab>\n\nAs @tab shows.";
    let engine = engine_with_doc(doc);

    let texts = engine.texts("/doc.typ", &[range_of(doc, "@tab")]);

    assert_eq!(texts[0].text, "Table 1");
}

#[test]
fn regions_should_skip_the_list_of_tables_copy_of_a_caption() {
    // The outline entry repeats the caption with its original spans; the
    // table's region must still be only where the table is.
    let doc = "#outline(target: figure.where(kind: table))\n\n#pagebreak()\n\n#figure(table(columns: 2)[a][b], caption: [Barriers])";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#figure(table(columns: 2)[a][b], caption: [Barriers])")], 0.0));
    assert_eq!(rect.page, 1, "the figure's own page, not the outline's");
}

#[test]
fn regions_should_cover_a_package_call_that_draws_nothing_of_its_own() {
    // Everything the call draws has spans in the package, none in the page.
    let doc = "Before the card.\n\n#import \"@local/cards:0.1.0\": card\n#card()\n\nAfter the card.";
    let mut engine = Engine::new();
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "typst.toml", b"[package]\nname = \"cards\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n".to_vec())
        .expect("valid package file");
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "lib.typ", b"#let card() = box(stroke: 1pt, inset: 6pt, width: 100%)[A card]\n".to_vec())
        .expect("valid package file");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rects = engine.regions(
        "/doc.typ",
        &[range_of(doc, "Before the card."), range_of(doc, "#card()"), range_of(doc, "After the card.")],
        0.0,
    );
    let (before, card, after) = (single(&rects[..1]), single(&rects[1..2]), single(&rects[2..]));
    assert!(card.y >= before.y + before.height - 0.01, "{rects:?}");
    assert!(card.y + card.height <= after.y + 0.01, "{rects:?}");
    assert!(card.height > 15.0, "the box with its inset: {rects:?}");
}

#[test]
fn regions_should_leave_a_page_header_from_a_template_out_of_a_package_call() {
    // A running header drawn by code (no span in the page) sits above; the
    // call's region must not reach up to it.
    let doc = "#set page(header: [Running header])\nBefore.\n\n#import \"@local/cards:0.1.0\": card\n#card()";
    let mut engine = Engine::new();
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "typst.toml", b"[package]\nname = \"cards\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n".to_vec())
        .expect("valid package file");
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "lib.typ", b"#let card() = box(stroke: 1pt, inset: 6pt)[A card]\n".to_vec())
        .expect("valid package file");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);
    let rects = engine.regions("/doc.typ", &[range_of(doc, "Before."), range_of(doc, "#card()")], 0.0);
    let (before, card) = (single(&rects[..1]), single(&rects[1..]));
    assert!(card.y >= before.y + before.height - 0.01, "{rects:?}");
}

#[test]
fn regions_should_give_a_package_call_s_output_to_the_call_not_its_import_line() {
    let doc = "Before.\n\n#import \"@local/cards:0.1.0\": card\n#card()\n\nAfter.";
    let mut engine = Engine::new();
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "typst.toml", b"[package]\nname = \"cards\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n".to_vec())
        .expect("valid package file");
    engine
        .world
        .add_package_file("@local/cards:0.1.0", "lib.typ", b"#let card() = box(stroke: 1pt, inset: 6pt)[A card]\n".to_vec())
        .expect("valid package file");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);
    let rects = engine.regions(
        "/doc.typ",
        &[range_of(doc, "#import \"@local/cards:0.1.0\": card"), range_of(doc, "#card()")],
        0.0,
    );
    assert!(rects[0].is_empty(), "the import line draws nothing: {rects:?}");
    assert_eq!(rects[1].len(), 1, "{rects:?}");
}

#[test]
fn regions_should_crop_a_block_to_its_own_column_on_a_two_column_page() {
    let doc = "#set page(columns: 2)\n#lorem(45)\n\n#rect(width: 30pt, height: 10pt)\n\n#lorem(120)";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#rect(width: 30pt, height: 10pt)")], 0.0));

    // The drawn area is 160pt wide; one column is under half of it.
    assert!(rect.width < 80.0 && !rect.whole, "{rect:?}");
}

#[test]
fn regions_should_give_a_call_the_whole_page_it_filled() {
    let doc = "#import \"/lib.typ\": cover\nIntro.\n\n#cover()\n\nAfter.";
    let mut engine = Engine::new();
    engine
        .world
        .set_file("/lib.typ", b"#let cover() = page[#text(20pt)[Cover page]]".to_vec())
        .expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#cover()")], 0.0));

    assert_eq!((rect.page, rect.whole, rect.width, rect.height), (1, true, 200.0, 300.0));
}

#[test]
fn regions_should_show_a_block_repeated_on_the_next_page_once() {
    let doc = "#for i in range(2) [#block[Same text] #pagebreak(weak: true)]";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[(0, doc.len())], 0.0));

    assert_eq!(rect.page, 1);
}

#[test]
fn regions_should_give_a_title_slide_its_page_when_it_prints_the_template_arguments() {
    let lib = "#let t = state(\"t\", none)\n#let conf(title: none, body) = { t.update(title); body }\n#let title-slide() = page(context t.get())";
    let doc = "#import \"/lib.typ\": conf, title-slide\n#show: conf.with(title: [My title])\n#title-slide()\n\n= First\n\nBody.";
    let mut engine = Engine::new();
    engine.world.set_file("/lib.typ", lib.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#title-slide()")], 0.0));

    assert_eq!((rect.page, rect.whole), (0, true));
}

#[test]
fn regions_should_share_whole_pages_among_calls_in_a_row() {
    let lib = "#let cover() = page[Cover]\n#let decl() = page[Declaration]\n#let outline-page() = { page[Contents 1]; page[Contents 2] }";
    let doc = "#import \"/lib.typ\": cover, decl, outline-page\n#cover()\n\n#decl()\n\n#outline-page()\n\n= First\n\nBody.";
    let mut engine = Engine::new();
    engine.world.set_file("/lib.typ", lib.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rects = engine.regions(
        "/doc.typ",
        &[range_of(doc, "#cover()"), range_of(doc, "#decl()"), range_of(doc, "#outline-page()")],
        0.0,
    );
    let pages: Vec<Vec<usize>> = rects.iter().map(|r| r.iter().map(|rect| rect.page).collect()).collect();

    assert_eq!(pages, vec![vec![0], vec![1], vec![2, 3]]);
}

#[test]
fn regions_should_give_a_call_its_page_when_comments_are_requested_before_it() {
    let lib = "#let cover() = page[Cover]\n#let decl() = page[Declaration]\n#let abstract(body) = page[Abstract]\n#let outline-page() = page[Contents]";
    let doc = "#import \"/lib.typ\": *\n// Cover\n#cover()\n\n// Declaration\n#decl()\n\n#abstract[Not drawn.]\n\n#outline-page()\n\n= First\n\nBody.";
    let mut engine = Engine::new();
    engine.world.set_file("/lib.typ", lib.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rects = engine.regions(
        "/doc.typ",
        &[
            range_of(doc, "// Cover"),
            range_of(doc, "#cover()"),
            range_of(doc, "// Declaration"),
            range_of(doc, "#decl()"),
            range_of(doc, "#outline-page()"),
        ],
        0.0,
    );
    let pages: Vec<Vec<usize>> = rects.iter().map(|r| r.iter().map(|rect| rect.page).collect()).collect();

    // The abstract (page 2) draws nothing of the source: the declaration
    // doesn't take its page, and the outline counts back from the heading.
    assert_eq!(pages, vec![vec![], vec![0], vec![], vec![1], vec![3]]);
}

#[test]
fn regions_should_cover_a_package_call_nested_in_a_block() {
    let lib = "#let mark() = rect(width: 40pt, height: 20pt)";
    let doc = "#import \"/lib.typ\": mark\nIntro.\n\n#block[\n  #mark()\n]\n\nOutro.";
    let mut engine = Engine::new();
    engine.world.set_file("/lib.typ", lib.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#mark()")], 0.0));

    // 20pt, plus the stroke.
    assert!((rect.height - 20.0).abs() < 2.0, "{rect:?}");
}

#[test]
fn regions_should_not_give_an_include_the_title_page_a_template_draws() {
    let chapter = "Chapter text.";
    // The template is in a package, or in the page itself: not a project file.
    let doc = "#let template(body) = { page[Title page]; body }\n#show: template\n\n#include \"/chapter.typ\"";
    let mut engine = Engine::new();
    engine.world.set_file("/chapter.typ", chapter.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let rects = engine.regions("/doc.typ", &[range_of(doc, "#include \"/chapter.typ\"")], 0.0);

    let pages: Vec<usize> = rects[0].iter().map(|rect| rect.page).collect();
    assert_eq!(pages, vec![1]);
}

/// A theorem box like a template's: a grey fill (`#e6e6e6`) and a blue left border.
const THM: &str = "#let thm(title, body) = block(fill: luma(230), stroke: (left: 2pt + blue), inset: 6pt)[*#title* #body]\n";

fn compiled(doc: &str) -> (Engine, Vec<String>) {
    let mut engine = Engine::new();
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    let output = engine.compile();
    assert!(output.ok, "{:?}", output.diagnostics);
    (engine, output.pages)
}

#[test]
fn editor_regions_should_crop_a_block_in_a_call_s_body_from_a_page_without_the_call_s_box() {
    let doc = format!("{THM}#thm(\"Theorem\")[Some text\n$ x^2 $\nMore text.]");
    let (engine, pages) = compiled(&doc);

    let found = engine.editor_regions("/doc.typ", &[range_of(&doc, "$ x^2 $")], 0.0);

    assert_eq!(found.rects[0].len(), 1);
    assert_eq!(found.pages.len(), 1);
    assert!(pages[0].contains("#e6e6e6") && pages[0].contains("#0074d9"), "the preview keeps the box");
    assert!(!found.pages[0].svg.contains("#e6e6e6"), "fill left out");
    assert!(!found.pages[0].svg.contains("#0074d9"), "border left out");
}

#[test]
fn editor_regions_should_keep_the_box_of_a_top_level_call() {
    let doc = format!("{THM}#thm(\"Theorem\")[$ x^2 $]");
    let (engine, _) = compiled(&doc);

    let found = engine.editor_regions("/doc.typ", &[range_of(&doc, "#thm(\"Theorem\")[$ x^2 $]")], 0.0);

    assert_eq!(found.rects[0].len(), 1);
    assert_eq!(found.pages, []);
}

#[test]
fn editor_regions_should_keep_a_nested_block_s_own_fill() {
    let doc = format!("{THM}#thm(\"Theorem\")[Some text\n#box(fill: red, inset: 2pt)[$x$]\nMore text.]");
    let (engine, _) = compiled(&doc);

    let found = engine.editor_regions("/doc.typ", &[range_of(&doc, "#box(fill: red, inset: 2pt)[$x$]")], 0.0);

    assert_eq!(found.pages.len(), 1);
    assert!(found.pages[0].svg.contains("#ff4136"), "the block's own red box stays");
    assert!(!found.pages[0].svg.contains("#e6e6e6"), "the theorem's fill goes");
}

#[test]
fn editor_regions_should_keep_a_box_around_more_than_the_block_s_call() {
    // A template wrapping the whole body in a filled block.
    let doc = "#show: body => block(fill: luma(230), inset: 4pt, body)\nIntro.\n\n#strong[Bold $x$]";
    let (engine, _) = compiled(doc);

    let found = engine.editor_regions("/doc.typ", &[range_of(doc, "$x$")], 0.0);

    assert_eq!(found.rects[0].len(), 1);
    assert_eq!(found.pages, []);
}

#[test]
fn regions_should_find_the_columns_under_a_centred_title_that_crosses_the_gutter() {
    // A two-column paper whose title spans both columns: its last line is
    // short and centred, so it crosses the gap between the columns.
    let doc = "#set page(columns: 2)\n#place(top + center, float: true, scope: \"parent\", text(14pt)[A Long Title That Wraps Over Two Lines\\ Short])\n#lorem(45)\n\n#rect(width: 30pt, height: 10pt)\n\n#lorem(120)";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#rect(width: 30pt, height: 10pt)")], 0.0));

    assert!(rect.width < 80.0 && !rect.whole, "{rect:?}");
}

#[test]
fn regions_should_find_a_short_second_column() {
    // The last page of a paper: a full left column, three lines on the right.
    let doc = "#set page(columns: 2)\n#lorem(40)\n#colbreak()\n#rect(width: 30pt, height: 10pt)\n\nOne line.\n\nAnother one.\n\nThe last.";
    let engine = engine_with_doc(doc);

    let rect = single(&engine.regions("/doc.typ", &[range_of(doc, "#rect(width: 30pt, height: 10pt)")], 0.0));

    assert!(rect.width < 80.0 && !rect.whole, "{rect:?}");
}

/// A two-column template whose title spans both columns, as charged-ieee's.
const TWO_COLUMN_LIB: &[u8] = b"#let conf(title: none, body) = {\n  set page(columns: 2)\n  place(top + center, float: true, scope: \"parent\", text(14pt, title))\n  body\n}\n#let boxed(body) = columns(2, body)";

fn engine_with_lib(doc: &str) -> Engine {
    let mut engine = Engine::new();
    engine.world.set_file("/lib.typ", TWO_COLUMN_LIB.to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    let output = engine.compile();
    assert!(output.ok, "{:?}", output.diagnostics);
    engine
}

#[test]
fn editor_regions_should_give_the_text_area_to_lay_the_document_out_wider() {
    let doc = "#set par(justify: true)\n#lorem(60)";
    let mut engine = engine_with_doc(doc);
    let block = range_of(doc, "#lorem(60)");
    let found = engine.editor_regions("/doc.typ", &[block], 0.0);
    let area = found.text_area.expect("a text area");
    assert!((area.page_width - 200.0).abs() < 0.01, "{area:?}");
    assert!((area.left - 20.0).abs() < 2.0 && (area.right - 20.0).abs() < 2.0, "ink may overhang a little: {area:?}");
    let before = single(&found.rects);

    let override_ = format!(
        "#set page(width: {}pt, margin: (left: {}pt, right: {}pt))\n",
        area.left + 300.0 + area.right,
        area.left,
        area.right
    );
    let laid_out = format!("{override_}{doc}");
    let shifted = (block.0 + override_.len(), block.1 + override_.len());
    let main = format!("{PAGE}#include \"/layout.typ\"\n");
    let wide = single(&engine.layout_regions(&main, "/layout.typ", &laid_out, &[shifted], 0.0).rects);

    assert!((wide.width - 300.0).abs() < 1.5, "{wide:?}");
    assert!((wide.y - before.y).abs() < 0.5, "the top margin stays: {before:?} {wide:?}");
    assert!(wide.height < before.height, "fewer, longer lines: {before:?} {wide:?}");
}

#[test]
fn layout_regions_should_give_a_column_block_the_text_width_in_one_column() {
    let header = "#import \"/lib.typ\": conf\n#show: conf.with(title: [A Title])\n";
    let body = "#lorem(40)\n\n#rect(width: 30pt, height: 10pt)\n\n#lorem(80)";
    let doc = format!("{header}{body}");
    let mut engine = engine_with_lib(&doc);
    let block = range_of(&doc, "#rect(width: 30pt, height: 10pt)");
    let before = single(&engine.regions("/doc.typ", &[block], 0.0));
    assert!(before.column && before.width < 80.0, "{before:?}");

    let override_ = "#set page(columns: 1)\n";
    let laid_out = format!("{header}{override_}{body}");
    let shifted = (block.0 + override_.len(), block.1 + override_.len());
    let main = format!("{PAGE}#include \"/layout.typ\"\n");
    let regions = engine.layout_regions(&main, "/layout.typ", &laid_out, &[shifted], 0.0);

    let after = single(&regions.rects);
    assert!(!after.column && after.width > 120.0, "{after:?}");
    assert!(regions.pages.iter().any(|page| page.page == after.page), "the page to crop from is there");
    // The last full compile is left alone.
    assert_eq!(single(&engine.regions("/doc.typ", &[block], 0.0)), before);
}

#[test]
fn layout_regions_should_give_nothing_when_the_template_puts_the_body_in_a_container() {
    let header = "#import \"/lib.typ\": boxed\n#show: boxed\n";
    let body = "#lorem(40)\n\n#rect(width: 30pt, height: 10pt)\n\n#lorem(80)";
    let mut engine = engine_with_lib(&format!("{header}{body}"));

    let override_ = "#set page(columns: 1)\n";
    let laid_out = format!("{header}{override_}{body}");
    let block = range_of(&laid_out, "#rect(width: 30pt, height: 10pt)");
    let main = format!("{PAGE}#include \"/layout.typ\"\n");
    let regions = engine.layout_regions(&main, "/layout.typ", &laid_out, &[block], 0.0);

    assert!(regions.rects.iter().all(Vec::is_empty), "{:?}", regions.rects);
}

#[test]
fn editor_regions_should_keep_the_text_area_inside_the_page_when_a_cover_bleeds_past_it() {
    // A cover whose background runs past the page edges, as a template's
    // cover image does: the editor's relayout would get negative margins and
    // cut the left of every block.
    let doc = "#import \"/cover.typ\": cover\n#cover\n#set par(justify: true)\n#lorem(60)";
    let mut engine = Engine::new();
    let cover = "#let cover = page(background: place(dx: -30pt, dy: -10pt, rect(width: 260pt, height: 320pt, fill: blue)))[]";
    engine.world.set_file("/cover.typ", cover.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(&format!("{PAGE}#include \"/doc.typ\"\n"));
    assert!(engine.compile().ok);

    let found = engine.editor_regions("/doc.typ", &[range_of(doc, "#lorem(60)")], 0.0);

    let area = found.text_area.expect("a text area");
    assert!((area.left - 20.0).abs() < 2.0 && (area.right - 20.0).abs() < 2.0, "{area:?}");
}
