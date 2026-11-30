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
