//! End-to-end tests of the compile → request → resolve → recompile loop.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use std::fmt::Write;

use mycel_world::{Engine, Request, ResourceResponse, Severity};

const REPO_DOC: &str = r#"
#import "@mycel/sdk:0.1.0": request, when-ready
#let r = request("https://api.example.com/repo")
#if r.status != "loading" {
  assert.eq(r.status, "ok")
  assert.eq(r.json.stars, 42)
}
#when-ready(r, res => [Stars: #res.json.stars])
"#;

fn resource_request(requests: &[Request]) -> (String, String, serde_json::Value) {
    requests
        .iter()
        .find_map(|r| match r {
            Request::Resource { kind, key, descriptor } => {
                Some((kind.clone(), key.clone(), descriptor.clone()))
            }
            Request::Package { .. } | Request::Font { .. } => None,
        })
        .expect("a resource request")
}

fn ok_json(body: &str) -> ResourceResponse {
    ResourceResponse::Ok {
        code: 200,
        content_type: "application/json".into(),
        body: body.as_bytes().to_vec(),
    }
}

#[test]
fn plain_document_compiles() {
    let mut engine = Engine::new();
    engine.world.set_main("= Hello\nThis is *Mycel*.");
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
    assert_eq!(out.pages.len(), 1);
    assert!(out.pages[0].starts_with("<svg"));
    assert_eq!(out.requests, []);
    assert!(engine.pdf().unwrap().starts_with(b"%PDF"));
}

#[test]
fn request_loads_then_resolves() {
    let mut engine = Engine::new();
    engine.world.set_main(REPO_DOC);

    // First pass: the resource is unknown, so the SDK reports "loading" and
    // the world records what to fetch.
    let first = engine.compile();
    assert!(first.ok, "{:?}", first.diagnostics);
    let (kind, key, descriptor) = resource_request(&first.requests);
    assert_eq!(kind, "http");
    assert_eq!(descriptor["url"], "https://api.example.com/repo");
    assert_eq!(descriptor["method"], "GET");

    // The host fetches and resolves; the second pass sees the data (the
    // asserts in the document would fail otherwise).
    engine.world.resolve_resource(&kind, &key, ok_json(r#"{"stars": 42}"#));
    let second = engine.compile();
    assert!(second.ok, "{:?}", second.diagnostics);
    assert_eq!(second.requests, []);
}

#[test]
fn resolved_data_reaches_the_document() {
    let mut engine = Engine::new();
    engine.world.set_main(REPO_DOC);
    let (kind, key, _) = resource_request(&engine.compile().requests);

    // Wrong data must make the document's assertion fail.
    engine.world.resolve_resource(&kind, &key, ok_json(r#"{"stars": 41}"#));
    let out = engine.compile();
    assert!(!out.ok);
    let err = out.diagnostics.iter().find(|d| d.severity == Severity::Error).unwrap();
    assert!(err.message.contains("equality assertion failed"), "{}", err.message);
    assert_eq!(err.file.as_deref(), Some("/main.typ"));
    assert!(err.range.is_some());
}

#[test]
fn errors_are_visible_to_the_document() {
    let mut engine = Engine::new();
    engine.world.set_main(
        r#"#import "@mycel/sdk:0.1.0": request
#let r = request("https://down.example.com")
#if r.status != "loading" { assert.eq(r.error, "boom") }"#,
    );
    let (kind, key, _) = resource_request(&engine.compile().requests);
    engine.world.resolve_resource(&kind, &key, ResourceResponse::Error { message: "boom".into() });
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
}

#[test]
fn failed_resources_are_retried_after_setting_the_document() {
    let mut engine = Engine::new();
    engine.world.set_main(REPO_DOC);
    let (kind, key, _) = resource_request(&engine.compile().requests);
    engine.world.resolve_resource(&kind, &key, ResourceResponse::Error { message: "boom".into() });
    assert_eq!(engine.compile().requests, [], "the error is cached for this render");

    // A new document (a reload or a page switch) asks again.
    engine.world.set_main(REPO_DOC);
    let (kind, key, _) = resource_request(&engine.compile().requests);

    // Success stays cached: the next document doesn't ask again.
    engine.world.resolve_resource(&kind, &key, ok_json(r#"{"stars": 42}"#));
    assert_eq!(engine.compile().requests, []);
    engine.world.set_main(REPO_DOC);
    assert_eq!(engine.compile().requests, []);
}

#[test]
fn request_bytes_feeds_images() {
    let mut engine = Engine::new();
    engine.world.set_main(
        r#"#import "@mycel/sdk:0.1.0": request-bytes
#let b = request-bytes("https://img.example.com/logo.svg")
#if b != none { image(b, format: "svg", width: 2cm) } else [loading]"#,
    );
    let (kind, key, _) = resource_request(&engine.compile().requests);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;
    engine.world.resolve_resource(
        &kind,
        &key,
        ResourceResponse::Ok { code: 200, content_type: "image/svg+xml".into(), body: svg.into() },
    );
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
    assert!(out.pages[0].contains("<image") || out.pages[0].contains("<rect") || out.pages[0].contains("<g"));
}

#[test]
fn context_is_served() {
    let mut engine = Engine::new();
    engine.world.set_context("page.json", br#"{"title": "Roadmap"}"#.to_vec());
    engine.world.set_main(
        r#"#import "@mycel/sdk:0.1.0": current-page
#assert.eq(current-page().title, "Roadmap")"#,
    );
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
}

#[test]
fn missing_package_is_requested_then_loaded() {
    let mut engine = Engine::new();
    engine.world.set_main(
        r#"#import "@preview/greeter:0.1.0": greet
#greet("Mycel")"#,
    );
    let first = engine.compile();
    assert!(!first.ok);
    assert_eq!(first.requests, vec![Request::Package { spec: "@preview/greeter:0.1.0".into() }]);
    assert!(first.diagnostics.is_empty(), "download errors are hidden: {:?}", first.diagnostics);

    let spec = "@preview/greeter:0.1.0";
    engine.world.add_package_file(spec, "typst.toml",
        b"[package]\nname = \"greeter\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n".to_vec()).unwrap();
    engine.world.add_package_file(spec, "lib.typ", b"#let greet(name) = [Hello, #name!]".to_vec()).unwrap();
    let second = engine.compile();
    assert!(second.ok, "{:?}", second.diagnostics);
    assert_eq!(second.requests, []);
}

#[test]
fn recompile_is_incremental() {
    let mut engine = Engine::new();
    let body = (0..200).fold(String::new(), |mut body, i| {
        let _ = write!(body, "== Section {i}\n#lorem(80)\n\n");
        body
    });
    engine.world.set_main(&body);
    let t = std::time::Instant::now();
    assert!(engine.compile().ok);
    let cold = t.elapsed();

    engine.world.set_main(&body.replacen("Section 100", "Section one hundred", 1));
    let t = std::time::Instant::now();
    assert!(engine.compile().ok);
    let warm = t.elapsed();
    eprintln!("cold compile: {cold:?}, warm recompile after small edit: {warm:?}");
    assert!(warm < cold, "warm {warm:?} should beat cold {cold:?}");
}

/// Mycel's GitHub card plugin, as the app's plugin catalog serves it.
const GITHUB_CARD: &str = "@mycel/github-card:0.2.0";

fn add_github_card(engine: &mut Engine) {
    for (path, text) in [
        ("/typst.toml", include_str!("../../../examples/plugins/github-card/0.2.0/typst.toml")),
        ("/lib.typ", include_str!("../../../examples/plugins/github-card/0.2.0/lib.typ")),
    ] {
        engine.world.add_package_file(GITHUB_CARD, path, text.as_bytes().to_vec()).expect("valid package file");
    }
}

#[test]
fn github_card_should_be_fetched_like_a_package_then_fetch_the_repo() {
    let mut engine = Engine::new();
    engine.world.set_main("#import \"@mycel/github-card:0.2.0\": repo-card\n#repo-card(\"typst/typst\")");

    // Plugins aren't built in: the host fetches the package first.
    let first = engine.compile();
    assert!(
        first.requests.contains(&Request::Package { spec: GITHUB_CARD.to_owned() }),
        "{:?}",
        first.requests
    );
    add_github_card(&mut engine);

    let second = engine.compile();
    assert!(second.ok, "{:?}", second.diagnostics);
    let (kind, key, descriptor) = resource_request(&second.requests);
    assert_eq!(descriptor["url"], "https://api.github.com/repos/typst/typst");

    engine.world.resolve_resource(
        &kind,
        &key,
        ok_json(r#"{"full_name":"typst/typst","description":null,"stargazers_count":7}"#),
    );
    let third = engine.compile();
    assert!(third.ok, "{:?}", third.diagnostics);
    assert_eq!(third.requests, []);
}

#[test]
fn github_card_should_show_githubs_message_when_rate_limited() {
    let mut engine = Engine::new();
    engine.world.set_main("#import \"@mycel/github-card:0.2.0\": repo-card\n#repo-card(\"typst/typst\")");
    add_github_card(&mut engine);
    let (kind, key, _) = resource_request(&engine.compile().requests);

    engine.world.resolve_resource(
        &kind,
        &key,
        ResourceResponse::Ok {
            code: 403,
            content_type: "application/json".into(),
            body: br#"{"message":"API rate limit exceeded"}"#.to_vec(),
        },
    );
    let out = engine.compile();

    // Before, `res.json.full_name` failed and the whole page stopped rendering.
    assert!(out.ok, "a failed request is no compile error: {:?}", out.diagnostics);
}

#[test]
fn plugin_manifest_should_ask_for_the_package_then_describe_it() {
    let mut engine = Engine::new();
    let missing = engine.plugin_manifest(GITHUB_CARD).expect("asks for the package");
    assert_eq!(missing.requests, [Request::Package { spec: GITHUB_CARD.to_owned() }]);

    add_github_card(&mut engine);
    let manifest = engine.plugin_manifest(GITHUB_CARD).expect("a plugin");
    assert_eq!(manifest.permissions.http, ["api.github.com"]);
    assert_eq!(manifest.commands[0].label, "GitHub repo card");
    assert_eq!(manifest.requests, []);
}

#[test]
fn plugin_manifest_should_ask_for_a_missing_package() {
    let engine = Engine::new();
    let manifest = engine.plugin_manifest("@preview/not-loaded:0.1.0").expect("a request, not an error");
    assert_eq!(manifest.requests, [Request::Package { spec: "@preview/not-loaded:0.1.0".into() }]);
}

#[test]
fn issue_card_should_fetch_the_issue_and_render_a_merged_pull_request() {
    let mut engine = Engine::new();
    engine.world.set_main("#import \"@mycel/github-card:0.2.0\": issue-card\n#issue-card(\"typst/typst#1\")");
    add_github_card(&mut engine);
    let (kind, key, descriptor) = resource_request(&engine.compile().requests);
    assert_eq!(descriptor["url"], "https://api.github.com/repos/typst/typst/issues/1");

    engine.world.resolve_resource(
        &kind,
        &key,
        ok_json(
            r#"{"number":1,"title":"Add named tuples","state":"closed","comments":1,
                "user":{"login":"reknih"},"labels":[{"name":"bug","color":"d73a4a"}],
                "pull_request":{"merged_at":"2020-07-15T21:49:46Z"}}"#,
        ),
    );
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
    assert_eq!(out.requests, []);
}

#[test]
fn issue_card_should_refuse_a_reference_without_a_number() {
    let mut engine = Engine::new();
    engine.world.set_main("#import \"@mycel/github-card:0.2.0\": issue-card\n#issue-card(\"typst/typst\")");
    add_github_card(&mut engine);
    let out = engine.compile();
    assert!(!out.ok);
    assert!(
        out.diagnostics.iter().any(|d| d.message.contains("owner/name#number")),
        "{:?}",
        out.diagnostics
    );
}

/// Mycel's callouts plugin: plain Typst, no network.
const CALLOUTS: &str = "@mycel/callouts:0.1.0";

#[test]
fn callouts_should_render_every_kind_without_requests() {
    let mut engine = Engine::new();
    for (path, text) in [
        ("/typst.toml", include_str!("../../../examples/plugins/callouts/0.1.0/typst.toml")),
        ("/lib.typ", include_str!("../../../examples/plugins/callouts/0.1.0/lib.typ")),
    ] {
        engine.world.add_package_file(CALLOUTS, path, text.as_bytes().to_vec()).expect("valid package file");
    }
    engine.world.set_main(
        "#import \"@mycel/callouts:0.1.0\": *\n\
         #note([a])\n#tip([b])\n#important(title: [Before])[c]\n#warning([d])\n#caution(title: none)[e]",
    );
    let out = engine.compile();
    assert!(out.ok, "{:?}", out.diagnostics);
    assert_eq!(out.requests, []);

    let manifest = engine.plugin_manifest(CALLOUTS).expect("a plugin");
    assert_eq!(manifest.permissions.http, Vec::<String>::new());
    let names: Vec<_> = manifest.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["note", "tip", "important", "warning", "caution"]);
}
