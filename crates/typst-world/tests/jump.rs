//! Click-to-source: mapping a point on a rendered page back to the source.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::{Engine, Jump};

/// A tiny page with no margin, so the text starts at the top left corner.
const PAGE: &str = "#set page(width: 120pt, height: 40pt, margin: 0pt)\n#set text(size: 10pt)\n";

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

#[test]
fn jump_from_click_should_return_offset_in_included_file_when_text_is_clicked() {
    let doc = "Hello world";
    let engine = engine_with_doc(doc);

    let jump = engine.jump_from_click(0, 3.0, 6.0);

    let Some(Jump::File { file, offset }) = jump else {
        panic!("expected a file jump, got {jump:?}");
    };
    assert_eq!((file.as_str(), offset < "Hello".len()), ("/doc.typ", true));
}

#[test]
fn jump_from_click_should_return_url_when_link_is_clicked() {
    let engine = engine_with_doc("#link(\"https://example.com\")[Go there]");

    let jump = engine.jump_from_click(0, 3.0, 6.0);

    assert_eq!(jump, Some(Jump::Url { url: "https://example.com".into() }));
}

#[test]
fn jump_from_click_should_return_none_when_empty_space_is_clicked() {
    let engine = engine_with_doc("Hi");

    assert_eq!(engine.jump_from_click(0, 110.0, 35.0), None);
}

#[test]
fn jump_from_click_should_return_none_when_page_does_not_exist() {
    let engine = engine_with_doc("Hi");

    assert_eq!(engine.jump_from_click(3, 3.0, 6.0), None);
}

#[test]
fn jump_from_click_should_return_none_before_any_compile() {
    assert_eq!(Engine::new().jump_from_click(0, 3.0, 6.0), None);
}

#[test]
fn jump_should_serialize_with_type_tag() {
    let json = serde_json::to_string(&Jump::File { file: "/doc.typ".into(), offset: 4 })
        .expect("serializable");

    assert_eq!(json, r#"{"type":"file","file":"/doc.typ","offset":4}"#);
}

#[test]
fn jump_from_cursor_should_find_text_on_its_page() {
    let engine = engine_with_doc("First\n#pagebreak()\nSecond page");

    let points = engine.jump_from_cursor("/doc.typ", "First\n#pagebreak()\nSec".len());

    assert_eq!(points.iter().map(|p| p.page).collect::<Vec<_>>(), [1]);
}

#[test]
fn jump_from_cursor_should_use_nearest_text_when_cursor_is_in_markup() {
    let engine = engine_with_doc("= Heading\n\nBody");

    // Offset 0 is the `=` marker, which has no place in the document.
    let points = engine.jump_from_cursor("/doc.typ", 0);

    assert_eq!(points.len(), 1);
}

#[test]
fn jump_from_cursor_should_use_shown_sources_when_later_compile_fails() {
    let doc = "First\n#pagebreak()\nSecond page";
    let mut engine = engine_with_doc(doc);
    // A failing edit that shifts every offset: the preview still shows the
    // old document, and offsets come from its source.
    let broken = format!("#let x = (\n{doc}");
    engine.world.set_file("/doc.typ", broken.into_bytes()).expect("valid path");
    assert!(!engine.compile().ok);

    let points = engine.jump_from_cursor("/doc.typ", doc.len() - 2);

    assert_eq!(points.iter().map(|p| p.page).collect::<Vec<_>>(), [1]);
}

#[test]
fn jump_from_cursor_should_skip_outline_entry_when_heading_is_on_its_page() {
    let doc = "#set page(height: auto)\n#outline()\n= Intro\nBody";
    let engine = engine_with_doc(doc);

    let points = engine.jump_from_cursor("/doc.typ", doc.find("Intro").expect("heading") + 2);

    // The outline's title and its entry come first; the heading is below them.
    assert_eq!(points.len(), 1);
    assert!(points[0].y > 30.0, "{points:?}");
}

#[test]
fn jump_from_cursor_should_skip_outline_entry_when_heading_is_on_a_later_page() {
    let doc = "#outline()\n#pagebreak()\n= Intro\nBody";
    let engine = engine_with_doc(doc);

    let points = engine.jump_from_cursor("/doc.typ", doc.find("Intro").expect("heading") + 2);

    assert_eq!(points.iter().map(|p| p.page).collect::<Vec<_>>(), [1]);
}

#[test]
fn jump_from_cursor_should_return_nothing_when_file_is_unknown() {
    let engine = engine_with_doc("Hello");

    assert_eq!(engine.jump_from_cursor("/other.typ", 0), []);
}

#[test]
fn compile_should_leave_out_unchanged_pages_when_reusing_pages() {
    let mut engine = engine_with_doc("One\n#pagebreak()\nTwo");
    engine.set_reuse_pages(true);
    let first = engine.compile();
    engine.world.set_file("/doc.typ", b"One\n#pagebreak()\nTwo changed".to_vec()).expect("valid path");

    let second = engine.compile();

    let rendered: Vec<bool> = second.pages.iter().map(|svg| !svg.is_empty()).collect();
    assert_eq!(
        (rendered, first.page_keys[0] == second.page_keys[0], first.page_keys[1] == second.page_keys[1]),
        (vec![false, true], true, false),
    );
}

#[test]
fn compile_should_render_every_page_when_not_reusing_pages() {
    let mut engine = engine_with_doc("One\n#pagebreak()\nTwo");

    let output = engine.compile();

    assert!(output.pages.iter().all(|svg| svg.starts_with("<svg")));
}
