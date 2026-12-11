//! Package introspection: exported functions, parameters and docs.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_world::{Engine, FunctionInfo, InspectError, ParamKind, Request};
use typst::syntax::package::PackageSpec;
use typst::syntax::{FileId, RootedPath, VirtualPath, VirtualRoot};

const SPEC: &str = "@preview/demo:0.1.0";

const MANIFEST: &str = r#"[package]
name = "demo"
version = "0.1.0"
entrypoint = "lib.typ"
"#;

const LIB: &str = r#"#import "parts.typ": theorem as thm

/// A demo template.
///
/// It sets the language.
#let conf(title: [Paper *Title*], lang: "en", ..rest, body) = {
  set text(lang: lang)
  body
}

#let accent = blue
"#;

const PARTS: &str = r"/// A theorem box.
#let theorem(name: none, body) = block(body)
";

fn engine_with_demo() -> Engine {
    let mut engine = Engine::new();
    for (path, text) in [("typst.toml", MANIFEST), ("lib.typ", LIB), ("parts.typ", PARTS)] {
        engine
            .world
            .add_package_file(SPEC, path, text.as_bytes().to_vec())
            .expect("valid package file");
    }
    engine
}

fn function(engine: &Engine, name: &str) -> FunctionInfo {
    engine
        .package_functions(SPEC)
        .expect("inspectable")
        .functions
        .into_iter()
        .find(|f| f.name == name)
        .expect("function exported")
}

#[test]
fn package_functions_should_list_only_functions_under_their_export_names() {
    let names: Vec<String> = engine_with_demo()
        .package_functions(SPEC)
        .expect("inspectable")
        .functions
        .into_iter()
        .map(|f| f.name)
        .collect();

    assert_eq!(names, ["conf", "thm"]);
}

#[test]
fn package_functions_should_keep_default_source_text() {
    let conf = function(&engine_with_demo(), "conf");

    let defaults: Vec<(Option<&str>, Option<&str>)> =
        conf.params.iter().map(|p| (p.name.as_deref(), p.default.as_deref())).collect();
    assert_eq!(
        defaults,
        [
            (Some("title"), Some("[Paper *Title*]")),
            (Some("lang"), Some("\"en\"")),
            (Some("rest"), None),
            (Some("body"), None),
        ]
    );
}

#[test]
fn package_functions_should_report_parameter_kinds() {
    let kinds: Vec<ParamKind> =
        function(&engine_with_demo(), "conf").params.iter().map(|p| p.kind).collect();

    assert_eq!(
        kinds,
        [ParamKind::Named, ParamKind::Named, ParamKind::Variadic, ParamKind::Positional]
    );
}

#[test]
fn package_functions_should_read_doc_comments_above_definitions() {
    let engine = engine_with_demo();

    assert_eq!(
        (function(&engine, "conf").docs, function(&engine, "thm").docs),
        (
            Some("A demo template.\n\nIt sets the language.".to_owned()),
            Some("A theorem box.".to_owned())
        )
    );
}

#[test]
fn package_functions_should_request_missing_package() {
    let result = Engine::new().package_functions(SPEC).expect("valid spec");

    assert_eq!(
        (result.functions.len(), result.requests),
        (0, vec![Request::Package { spec: SPEC.to_owned() }])
    );
}

#[test]
fn package_functions_should_leave_earlier_requests_to_the_host() {
    let engine = engine_with_demo();
    // A read of a missing package records a request for the host's loop.
    let other: PackageSpec = "@preview/other:1.0.0".parse().expect("valid spec");
    let path = VirtualPath::new("lib.typ").expect("valid path");
    let id = FileId::new(RootedPath::new(VirtualRoot::Package(other), path));
    assert!(typst::World::file(&engine.world, id).is_err());

    let _ = engine.package_functions(SPEC).expect("inspectable");

    assert_eq!(
        engine.world.take_requests(),
        [Request::Package { spec: "@preview/other:1.0.0".to_owned() }]
    );
}

#[test]
fn package_functions_should_reject_invalid_spec() {
    assert_eq!(
        Engine::new().package_functions("not a spec"),
        Err(InspectError::InvalidSpec("not a spec".to_owned()))
    );
}

#[test]
fn function_info_should_take_positional_when_it_has_a_body() {
    assert!(function(&engine_with_demo(), "thm").takes_positional());
}

#[test]
fn package_functions_should_list_a_project_template_file() {
    let mut engine = Engine::new();
    engine
        .world
        .set_file("/template.typ", b"/// The thesis.\n#let thesis(title: [T], body) = body\n".to_vec())
        .expect("valid path");

    let found = engine.package_functions("template.typ").expect("project file");

    let names: Vec<&str> = found.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["thesis"]);
}

#[test]
fn package_functions_should_refuse_paths_outside_the_project() {
    let engine = Engine::new();

    let error = engine.package_functions("../secret.typ").expect_err("not a project file");

    assert!(matches!(error, InspectError::InvalidSpec(_)));
}

#[test]
fn package_functions_should_mark_what_the_package_passes_on_from_elsewhere() {
    const THESIS: &str = "@preview/thesis:0.1.0";
    const ICONS: &str = "@preview/icons:0.1.0";
    let mut engine = Engine::new();
    let files = [
        (THESIS, "typst.toml", "[package]\nname = \"thesis\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n"),
        // Re-exports every icon, and Typst's own `text`.
        (THESIS, "lib.typ", "#import \"@preview/icons:0.1.0\": *\n#let text = text\n#let theorem(body) = block(body)\n"),
        (ICONS, "typst.toml", "[package]\nname = \"icons\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n"),
        (ICONS, "lib.typ", "#let fa-up() = [↑]\n#let fa-down() = [↓]\n"),
    ];
    for (spec, path, text) in files {
        engine.world.add_package_file(spec, path, text.as_bytes().to_vec()).expect("valid package file");
    }

    let found = engine.package_functions(THESIS).expect("inspectable");
    let own: Vec<String> = found.functions.iter().filter(|f| !f.reexported).map(|f| f.name.clone()).collect();
    let passed_on: Vec<String> = found.functions.iter().filter(|f| f.reexported).map(|f| f.name.clone()).collect();

    assert_eq!(own, ["theorem"]);
    assert_eq!(passed_on, ["fa-down", "fa-up", "text"]);
}

#[test]
fn defined_functions_should_read_a_template_from_its_definition() {
    let code = "#import \"@preview/x:0.1.0\": *\n\n/// The paper's look.\n#let conf(title: [Paper], authors: (), doc) = {\n  doc\n}\n#let rest(..args) = none\n#let value = 1\n";
    let found = mycel_world::defined_functions(code);
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["conf", "rest"]);
    let conf = &found[0];
    assert_eq!(conf.docs.as_deref(), Some("The paper's look."));
    let params: Vec<(Option<&str>, ParamKind, Option<&str>)> =
        conf.params.iter().map(|p| (p.name.as_deref(), p.kind, p.default.as_deref())).collect();
    assert_eq!(
        params,
        [
            (Some("title"), ParamKind::Named, Some("[Paper]")),
            (Some("authors"), ParamKind::Named, Some("()")),
            (Some("doc"), ParamKind::Positional, None),
        ]
    );
    assert_eq!(found[1].params[0].kind, ParamKind::Variadic);
}
