//! Font store requests: unknown font families become requests, once each.

use mycel_world::{Engine, Request, Severity};

const DOC: &str = "#set text(font: \"TeX Gyre Pagella\")\nHello";

fn unknown_font_warnings(engine: &mut Engine) -> (Vec<Request>, usize) {
    let output = engine.compile();
    let warnings = output
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning && d.message.starts_with("unknown font family"))
        .count();
    (output.requests, warnings)
}

#[test]
fn compile_should_request_an_unknown_font_family_and_hide_its_warning() {
    let mut engine = Engine::new();
    engine.world.set_main(DOC);

    assert_eq!(
        unknown_font_warnings(&mut engine),
        (vec![Request::Font { family: "tex gyre pagella".to_owned() }], 0)
    );
}

#[test]
fn compile_should_warn_instead_of_requesting_again_when_the_store_lacks_the_font() {
    let mut engine = Engine::new();
    engine.world.set_main(DOC);
    let _ = engine.compile();

    assert_eq!(unknown_font_warnings(&mut engine), (vec![], 1));
}

#[test]
fn compile_should_not_request_fonts_the_world_has() {
    let mut engine = Engine::new();
    engine.world.set_main("#set text(font: \"Libertinus Serif\")\nHello");

    assert_eq!(unknown_font_warnings(&mut engine), (vec![], 0));
}
