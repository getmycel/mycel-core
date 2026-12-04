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

// ---- packages with several starters (a thesis and a report) --------------

const REPORT: &str = "#import \"@preview/demo:0.1.0\": long-report\n#show: long-report.with(title: [R])\n= Report\n";

fn two_starters(manifest: &str) -> Engine {
    engine_with(&[
        ("typst.toml", manifest),
        ("lib.typ", "#let conf(body) = body\n#let long-report(title: none, body) = body"),
        ("template/main.typ", STARTER),
        ("template/long-report.typ", REPORT),
        ("template/refs.bib", "@book{a, title={A}}"),
        ("template/notes.typ", "Some notes, not a starter."),
    ])
}

#[test]
fn template_starter_should_find_starters_that_show_a_function_of_the_package() {
    let starter = two_starters(MANIFEST).template_starter(SPEC).expect("a template");

    let found: Vec<(&str, &str)> = starter.starters.iter().map(|s| (s.name.as_str(), s.entrypoint.as_str())).collect();
    assert_eq!(found, [("Conf", "main.typ"), ("Long report", "long-report.typ")]);
}

#[test]
fn template_starter_for_should_open_the_chosen_starter_without_the_other_one() {
    let starter = two_starters(MANIFEST).template_starter_for(SPEC, Some("long-report.typ")).expect("a template");

    assert_eq!(starter.source, REPORT);
    assert!(starter.files.contains(&"refs.bib".to_owned()), "{:?}", starter.files);
    assert!(!starter.files.contains(&"main.typ".to_owned()), "{:?}", starter.files);
}

#[test]
fn template_starter_should_prefer_the_tool_mycel_list() {
    let manifest = format!(
        "{MANIFEST}\n[tool.mycel]\ntemplates = [\n  {{ name = \"Thesis\", entrypoint = \"main.typ\" }},\n  {{ name = \"Long report\", entrypoint = \"long-report.typ\", thumbnail = \"report.png\" }},\n]\n"
    );

    let starter = two_starters(&manifest).template_starter_for(SPEC, Some("long-report.typ")).expect("a template");

    assert_eq!(starter.starters.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Thesis", "Long report"]);
    assert_eq!(starter.thumbnail.as_deref(), Some("report.png"));
}

#[test]
fn template_starter_should_list_no_choice_for_a_single_starter() {
    assert_eq!(demo().template_starter(SPEC).expect("a template").starters, []);
}

#[test]
fn template_starter_for_should_reject_paths_outside_the_template() {
    let result = two_starters(MANIFEST).template_starter_for(SPEC, Some("../lib.typ"));

    assert!(matches!(result, Err(TemplateError::MissingEntrypoint { .. })));
}

#[test]
fn template_starter_for_should_keep_a_sibling_starter_the_chosen_one_includes() {
    let main = format!("{STARTER}#include \"long-report.typ\"\n");
    let engine = engine_with(&[
        ("typst.toml", MANIFEST),
        ("lib.typ", "#let conf(body) = body\n#let long-report(title: none, body) = body"),
        ("template/main.typ", main.as_str()),
        ("template/long-report.typ", REPORT),
    ]);
    let starter = engine.template_starter(SPEC).expect("a template");

    assert!(starter.files.contains(&"long-report.typ".to_owned()), "{:?}", starter.files);
}

#[test]
fn template_starter_should_keep_a_copy_of_an_entrypoint_that_reads_itself() {
    let main = format!("{STARTER}#raw(read(\"main.typ\"))\n");
    let engine = engine_with(&[("typst.toml", MANIFEST), ("lib.typ", "#let conf(body) = body"), ("template/main.typ", main.as_str())]);
    let starter = engine.template_starter(SPEC).expect("a template");

    assert!(starter.files.contains(&"main.typ".to_owned()), "{:?}", starter.files);
}

#[test]
fn template_starter_should_keep_starters_included_through_another_one() {
    let chapter = "#import \"@preview/demo:0.1.0\": conf\n#show: conf\n#include \"section.typ\"\n";
    let section = "#import \"@preview/demo:0.1.0\": conf\n#show: conf\n= Section\n";
    let main = format!("{STARTER}#include \"chapter.typ\"\n");
    let engine = engine_with(&[
        ("typst.toml", MANIFEST),
        ("lib.typ", "#let conf(body) = body"),
        ("template/main.typ", main.as_str()),
        ("template/chapter.typ", chapter),
        ("template/section.typ", section),
        ("template/unused.typ", section),
    ]);
    let starter = engine.template_starter(SPEC).expect("a template");

    assert_eq!(starter.files, ["chapter.typ", "section.typ"]);
}
