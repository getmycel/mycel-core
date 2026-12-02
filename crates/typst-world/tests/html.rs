//! HTML export: the project compiled for Typst's HTML target.

use mycel_world::{Engine, HtmlOutput};

fn html_of(main: &str) -> HtmlOutput {
    let mut engine = Engine::new();
    engine.world.set_main(main);
    engine.html()
}

fn page(main: &str) -> String {
    let out = html_of(main);
    out.html.unwrap_or_else(|| panic!("HTML export failed: {:?}", out.diagnostics))
}

#[test]
fn html_should_export_headings_as_heading_elements() {
    let html = page("= Title\n\n== Section\n\nSome text.");

    assert!(html.contains("<h2>Title</h2>") && html.contains("<h3>Section</h3>"), "{html}");
}

#[test]
fn html_should_export_math_as_mathml() {
    let html = page("$ a^2 + b^2 = c^2 $");

    assert!(html.contains("<math"), "{html}");
}

#[test]
fn html_should_report_page_setup_as_ignored() {
    let out = html_of("#set page(width: 10cm)\nText.");

    assert!(
        out.diagnostics.iter().any(|d| d.message == "page set rule was ignored during HTML export"),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn html_should_return_no_page_when_compile_fails() {
    let out = html_of("#undefined-function()");

    assert!(out.html.is_none());
}

#[test]
fn paged_compile_should_still_work_with_html_feature_enabled() {
    let mut engine = Engine::new();
    engine.world.set_main("#html.elem(\"div\")[In HTML only]\nText.");

    let output = engine.compile();

    assert!(output.ok, "{:?}", output.diagnostics);
    let _ = engine.pdf().expect("PDF export");
}
