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
