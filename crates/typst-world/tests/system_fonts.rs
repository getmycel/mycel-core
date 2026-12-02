//! System fonts: found by the scan and used without reading every file.
#![cfg(feature = "system-fonts")]

use mycel_world::{Engine, system_fonts};

#[test]
fn document_should_use_an_installed_family_when_system_fonts_are_added() {
    let fonts = system_fonts();
    // A machine without fonts (a bare CI container) has nothing to test.
    let Some(family) = fonts.iter().map(|f| f.info.family.clone()).find(|f| !f.contains('"')) else {
        return;
    };
    let mut engine = Engine::new();
    let added = engine.world.add_font_files(&fonts);
    engine.world.set_main(&format!("#set text(font: \"{family}\")\nHello"));

    let output = engine.compile();

    assert!(added > 0);
    assert!(
        output.ok && !output.diagnostics.iter().any(|d| d.message.starts_with("unknown font family")),
        "{family}: {:?}",
        output.diagnostics
    );
}
