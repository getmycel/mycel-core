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
