//! Project files: adding and removing them.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::Engine;

#[test]
fn remove_file_should_make_the_file_unavailable_to_compiles() {
    let mut engine = Engine::new();
    engine.world.set_file("/data.txt", b"hi".to_vec()).expect("valid path");
    engine.world.set_main("#read(\"/data.txt\")");
    assert!(engine.compile().ok);

    let removed = engine.world.remove_file("/data.txt").expect("valid path");

    assert_eq!((removed, engine.compile().ok), (true, false));
}

#[test]
fn remove_file_should_report_missing_file() {
    assert!(!Engine::new().world.remove_file("/nope.bib").expect("valid path"));
}

#[test]
fn remove_file_should_keep_main() {
    let mut engine = Engine::new();
    engine.world.set_main("Hello");

    let removed = engine.world.remove_file("/main.typ").expect("valid path");

    assert_eq!((removed, engine.world.main_text()), (false, "Hello"));
}

/// A 1×1 image.
const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;

fn engine_with_files() -> Engine {
    let mut engine = Engine::new();
    engine.world.set_file("/assets/used.svg", SVG.to_vec()).expect("valid path");
    engine.world.set_file("/assets/unused.svg", SVG.to_vec()).expect("valid path");
    engine.world.set_file("/refs.txt", b"hi".to_vec()).expect("valid path");
    engine
        .world
        .set_file("/doc.typ", b"#image(\"assets/used.svg\")\n#read(\"refs.txt\")\nText".to_vec())
        .expect("valid path");
    engine.world.set_main("#include \"/doc.typ\"");
    engine
}

#[test]
fn compile_should_report_the_project_files_it_read() {
    let output = engine_with_files().compile();

    assert!(output.ok, "{:?}", output.diagnostics);
    assert_eq!(output.files_read, ["/assets/used.svg", "/doc.typ", "/refs.txt"]);
}

#[test]
fn compile_should_report_files_read_by_cached_results_after_an_edit() {
    let mut engine = engine_with_files();
    assert!(engine.compile().ok);
    engine
        .world
        .set_file("/doc.typ", b"#image(\"assets/used.svg\")\n#read(\"refs.txt\")\nMore text".to_vec())
        .expect("valid path");

    let edited = engine.compile();
    let unchanged = engine.compile();

    assert_eq!(edited.files_read, ["/assets/used.svg", "/doc.typ", "/refs.txt"]);
    assert_eq!(unchanged.files_read, edited.files_read);
}
