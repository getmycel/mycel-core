//! "New from template": reading a template package's starter files.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::{Engine, Request, TemplateError};

const SPEC: &str = "@preview/demo:0.1.0";

const MANIFEST: &str = r#"[package]
name = "demo"
version = "0.1.0"
entrypoint = "lib.typ"

[template]
path = "template"
entrypoint = "main.typ"
thumbnail = "thumb.png"
"#;

const STARTER: &str = "#import \"@preview/demo:0.1.0\": conf\n#show: conf\n= Hello\n";

fn engine_with(files: &[(&str, &str)]) -> Engine {
    let mut engine = Engine::new();
    for (path, text) in files {
        engine
            .world
            .add_package_file(SPEC, path, text.as_bytes().to_vec())
            .expect("valid package file");
    }
    engine
}

fn demo() -> Engine {
    engine_with(&[
        ("typst.toml", MANIFEST),
        ("lib.typ", "#let conf(body) = body"),
        ("template/main.typ", STARTER),
        ("template/refs.bib", "@book{a, title={A}}"),
        ("template/chapters/intro.typ", "Intro"),
    ])
}

#[test]
fn template_starter_should_return_entrypoint_source() {
    let starter = demo().template_starter(SPEC).expect("a template");

    assert_eq!((starter.entrypoint.as_str(), starter.source.as_str()), ("main.typ", STARTER));
}

#[test]
fn template_starter_should_list_other_template_files_relative_to_the_directory() {
    let starter = demo().template_starter(SPEC).expect("a template");

    assert_eq!(starter.files, ["chapters/intro.typ", "refs.bib"]);
}

#[test]
fn template_starter_should_request_missing_package() {
    let starter = Engine::new().template_starter(SPEC).expect("valid spec");

    assert_eq!(starter.requests, [Request::Package { spec: SPEC.to_owned() }]);
}

#[test]
fn template_starter_should_reject_package_without_template_section() {
    let engine = engine_with(&[(
        "typst.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n",
    )]);

    assert_eq!(engine.template_starter(SPEC), Err(TemplateError::NotATemplate(SPEC.to_owned())));
}

#[test]
fn template_starter_should_reject_missing_entrypoint() {
    let engine = engine_with(&[("typst.toml", MANIFEST)]);

    assert!(matches!(engine.template_starter(SPEC), Err(TemplateError::MissingEntrypoint { .. })));
}

#[test]
fn template_file_should_read_files_relative_to_template_directory() {
    assert_eq!(demo().template_file(SPEC, "refs.bib").as_deref(), Some(&b"@book{a, title={A}}"[..]));
}

#[test]
fn template_file_should_refuse_paths_leaving_the_template_directory() {
    assert_eq!(demo().template_file(SPEC, "../lib.typ"), None);
}
