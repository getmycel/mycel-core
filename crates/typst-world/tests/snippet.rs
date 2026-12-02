//! Rendering one block on its own, beside the last full compile.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::Engine;

const MAIN: &str = "#set page(width: 200pt, height: 200pt, margin: 10pt)\n#include \"/doc.typ\"\n";
const SNIPPET_MAIN: &str = "#set page(width: 200pt, height: 200pt, margin: 10pt)\n#include \"/block.typ\"\n";

fn compiled(doc: &str) -> Engine {
    let mut engine = Engine::new();
    engine.world.set_file("/doc.typ", doc.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main(MAIN);
    let output = engine.compile();
    assert!(output.ok, "{:?}", output.diagnostics);
    engine
}

#[test]
fn render_snippet_should_return_the_block_page_and_area() {
    let mut engine = compiled("Hello");
    let source = "$ a^2 + b^2 = c^2 $";

    let pages = engine.render_snippet(SNIPPET_MAIN, "/block.typ", source, (0, source.len()), 0.0);

    assert_eq!(pages.len(), 1);
    assert!(pages[0].svg.starts_with("<svg"));
    assert!(pages[0].rects.first().is_some_and(|r| r.width > 0.0 && r.height > 0.0));
}

#[test]
fn render_snippet_should_leave_the_last_full_compile_alone() {
    let doc = "Before\n\n$ x $\n";
    let math = doc.find('$').expect("math");
    let mut engine = compiled(doc);
    let before = engine.regions("/doc.typ", &[(math, math + 5)], 0.0);

    let _ = engine.render_snippet(SNIPPET_MAIN, "/block.typ", "$ y = 1 $", (0, 9), 0.0);

    assert_eq!(engine.regions("/doc.typ", &[(math, math + 5)], 0.0), before);
    assert_eq!(engine.world.main_text(), MAIN);
}

#[test]
fn render_snippet_should_return_nothing_when_the_block_does_not_compile() {
    let mut engine = compiled("Hello");
    let source = "#undefined-thing()";

    let pages = engine.render_snippet(SNIPPET_MAIN, "/block.typ", source, (0, source.len()), 0.0);

    assert!(pages.is_empty());
}
