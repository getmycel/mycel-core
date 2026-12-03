//! Packages bundled with a document (`.mycel` files): read from the project's
//! `packages/` folder, and reported for bundling.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::{Engine, Request};

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n";
const LIB: &str = "#let hello = [Hello from the bundle]\n";

fn engine_with_bundle() -> Engine {
    let mut engine = Engine::new();
    let base = "/packages/local/demo/0.1.0";
    engine.world.set_file(&format!("{base}/typst.toml"), MANIFEST.as_bytes().to_vec()).expect("valid path");
    engine.world.set_file(&format!("{base}/lib.typ"), LIB.as_bytes().to_vec()).expect("valid path");
    engine.world.set_main("#import \"@local/demo:0.1.0\": hello\n#hello\n");
    engine
}

#[test]
fn compile_should_read_a_bundled_package_without_requesting_it() {
    let mut engine = engine_with_bundle();

    let output = engine.compile();

    assert!(output.ok, "{:?}", output.diagnostics);
    assert!(!output.requests.iter().any(|r| matches!(r, Request::Package { .. })), "{:?}", output.requests);
}

#[test]
fn files_read_should_include_the_bundled_package_files_a_compile_used() {
    let mut engine = engine_with_bundle();

    let output = engine.compile();
    // A second compile reuses cached results, and still reports them.
    let again = engine.compile();

    let expected = ["/packages/local/demo/0.1.0/lib.typ", "/packages/local/demo/0.1.0/typst.toml"];
    assert_eq!(output.files_read, expected);
    assert_eq!(again.files_read, expected);
}

#[test]
fn used_packages_should_list_the_packages_the_last_compile_read() {
    let mut engine = engine_with_bundle();

    let _ = engine.compile();

    assert_eq!(engine.used_packages(), ["@local/demo:0.1.0".to_owned()]);
}

#[test]
fn used_packages_should_leave_out_the_sdk() {
    let mut engine = Engine::new();
    engine.world.set_main("#import \"@mycel/sdk:0.1.0\": current-page\nHi\n");

    let output = engine.compile();

    assert!(output.ok, "{:?}", output.diagnostics);
    assert!(engine.used_packages().is_empty(), "{:?}", engine.used_packages());
}

#[test]
fn package_paths_should_list_a_loaded_package() {
    let mut engine = Engine::new();
    engine.world.add_package_file("@local/demo:0.1.0", "/typst.toml", MANIFEST.as_bytes().to_vec()).expect("valid");
    engine.world.add_package_file("@local/demo:0.1.0", "/lib.typ", LIB.as_bytes().to_vec()).expect("valid");

    let paths = engine.world.package_paths("@local/demo:0.1.0").expect("loaded");

    assert_eq!(paths, ["/lib.typ", "/typst.toml"]);
    assert_eq!(engine.world.package_bytes("@local/demo:0.1.0", "/lib.typ"), Some(LIB.as_bytes()));
}
