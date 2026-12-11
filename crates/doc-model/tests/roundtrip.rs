//! Round-trip tests between blocks and Typst.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]
//!
//! The strongest check is semantic: a Typst document imported into blocks and
//! serialized again must *render identically* (same SVG pages) to the original.

use mycel_doc_model::{FnArg, Mark, Node, Template, from_typst, kind, mark, to_typst};
use mycel_world::Engine;
use pretty_assertions::assert_eq;

fn render(source: &str) -> Vec<String> {
    let mut engine = Engine::new();
    engine.world.set_main(source);
    let out = engine.compile();
    assert!(out.ok, "does not compile: {:?}\n---\n{source}", out.diagnostics);
    out.pages
}

fn typ(doc: &Node) -> String {
    to_typst(doc).expect("serializes").source
}

fn text(s: &str) -> Node {
    Node::text(s, vec![])
}

fn marked(s: &str, marks: &[&str]) -> Node {
    Node::text(s, marks.iter().map(|m| Mark::new(m)).collect())
}

fn para(content: Vec<Node>) -> Node {
    Node::new(kind::PARAGRAPH).with(content)
}

fn doc(content: Vec<Node>) -> Node {
    Node::new(kind::DOC).with(content)
}

/// blocks → typ → blocks gives back the same blocks.
fn assert_blocks_round_trip(original: &Node) {
    let source = typ(original);
    let imported = from_typst(&source);
    assert_eq!(imported.without_ids(), original.clone().without_ids(), "via:\n{source}");
}

/// typ → blocks → typ renders identically, and is stable after one pass.
fn assert_typst_round_trip(source: &str) {
    let blocks = from_typst(source);
    let once = typ(&blocks);
    assert_eq!(render(&once), render(source), "rendering changed; serialized:\n{once}");
    let twice = typ(&from_typst(&once));
    assert_eq!(twice, once, "not stable after one round trip");
}

// ---- serializer output ------------------------------------------------------

#[test]
fn serializer_should_emit_plain_typst_for_common_blocks() {
    let d = doc(vec![
        Node::new(kind::HEADING).attr("level", 2).with(vec![text("Intro")]),
        para(vec![text("Hello "), marked("bold", &[mark::BOLD]), text(" world.")]),
        Node::new(kind::BULLET_LIST).with(vec![
            Node::new(kind::LIST_ITEM).with(vec![para(vec![text("one")])]),
            Node::new(kind::LIST_ITEM).with(vec![para(vec![text("two")])]),
        ]),
    ]);
    assert_eq!(typ(&d), "== Intro\n\nHello *bold* world.\n\n- one\n- two\n");
}

#[test]
fn serializer_should_escape_markup_characters() {
    let d = doc(vec![para(vec![text("50% of #tags cost $5 * 2 [maybe] <x> @me ~ a_b `c` // no")])]);
    let source = typ(&d);
    assert_eq!(source, "50% of \\#tags cost \\$5 \\* 2 \\[maybe\\] \\<x> \\@me \\~ a\\_b \\`c\\` \\// no\n");
    assert_blocks_round_trip(&d);
}

#[test]
fn serializer_should_escape_line_start_markers() {
    for start in ["- not a list", "+ not an enum", "= not a heading", "12. not numbered", "/ not a term"] {
        let d = doc(vec![para(vec![text(start)])]);
        assert_blocks_round_trip(&d);
    }
}

#[test]
fn serializer_should_use_functions_for_mid_word_marks() {
    let d = doc(vec![para(vec![text("un"), marked("believ", &[mark::BOLD]), text("able")])]);
    assert_eq!(typ(&d), "un#strong[believ]able\n");
    assert_blocks_round_trip(&d);
}

#[test]
fn serializer_should_not_let_text_continue_a_code_expression() {
    let d = doc(vec![para(vec![
        marked("x", &[mark::UNDERLINE]),
        text(".field (call) and more"),
    ])]);
    assert_blocks_round_trip(&d);
    render(&typ(&d));
}

#[test]
fn serializer_should_emit_template_header() {
    let mut d = doc(vec![para(vec![text("Body")])]);
    let template = Template {
        package: "@preview/charged-ieee:0.1.4".into(),
        items: vec!["ieee".into()],
        module: None,
        name: "ieee".into(),
        args: vec![FnArg::named("title", "[A paper]")],
        preamble: Vec::new(),
        import_at: 0,
        closure: None,
        args_end: Vec::new(),
        class: None,
        document: None,
    };
    d.attrs.insert("template".into(), serde_json::to_value(&template).unwrap());
    assert_eq!(
        typ(&d),
        "#import \"@preview/charged-ieee:0.1.4\": ieee\n#show: ieee.with(\n  title: [A paper],\n)\n\nBody\n"
    );
    assert_blocks_round_trip(&d);
}

#[test]
fn importer_should_read_a_local_template_file_header() {
    let source = "#import \"template.typ\": thesis\n#show: thesis.with(\n  title: [My thesis],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template: Template = serde_json::from_value(d.attrs["template"].clone()).unwrap();
    assert_eq!((template.package.as_str(), template.name.as_str()), ("template.typ", "thesis"));
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_find_a_template_header_after_comments() {
    let source = "// How to compile this\n// typst compile main.typ\n\n#import \"@local/thesis:0.2.1\": thesis, appendix\n\n#show: thesis.with(\n  title: [T],\n  keywords: (\"a\", \"b\"),\n)\n\n= Intro\n";
    let d = mycel_doc_model::from_typst(source);
    let template: Template = serde_json::from_value(d.attrs["template"].clone()).unwrap();
    assert_eq!((template.package.as_str(), template.import_at), ("@local/thesis:0.2.1", 3));
    assert_eq!(d.content[0].kind.as_str(), "heading");
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_keep_a_comment_above_a_statement_as_its_own_block() {
    let source = "Intro\n\n// A note\n// on two lines\n#let x = 1\n#let y = 2\n// trailing note\n\nAfter\n";
    let d = mycel_doc_model::from_typst(source);
    let raws: Vec<&str> = d
        .content
        .iter()
        .filter(|n| n.kind == kind::RAW_TYPST)
        .map(|n| n.str_attr("source").unwrap_or_default())
        .collect();
    assert_eq!(raws, ["// A note\n// on two lines", "#let x = 1\n#let y = 2", "// trailing note"]);
    assert_eq!(typ(&d), source);
    assert_typst_round_trip(source);
}

#[test]
fn importer_should_drop_the_semicolon_after_the_show_rule() {
    let source = "#import \"@preview/obsidius:0.2.0\": *\n#show: notes.with(\"My notes\");\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_some());
    assert_eq!(typ(&d), "#import \"@preview/obsidius:0.2.0\": *\n#show: notes.with(\n  \"My notes\",\n)\n\nBody\n");
}

#[test]
fn importer_should_keep_a_labelled_call_as_a_block() {
    let source = "As in @tab here\n\n#figure(table(columns: 2)[a][b], caption: [Barriers]) <tab>\n\nAfter.\n";
    let d = mycel_doc_model::from_typst(source);
    let figure = &d.content[1];
    assert_eq!(
        (figure.kind.as_str(), figure.str_attr("label"), figure.str_attr("name")),
        (kind::FUNCTION_BLOCK, Some("<tab>"), Some("figure"))
    );
    assert_eq!(typ(&d), source);
}

#[test]
fn serializer_should_record_block_spans() {
    let d = doc(vec![
        Node::new(kind::HEADING).attr("level", 1).attr("id", "h").with(vec![text("T")]),
        para(vec![text("Body")]).attr("id", "p"),
    ]);
    let out = to_typst(&d).unwrap();
    let span = |id: &str| out.spans.iter().find(|s| s.id.as_deref() == Some(id)).unwrap();
    assert_eq!(&out.source[span("h").start..span("h").end], "= T");
    assert_eq!(&out.source[span("p").start..span("p").end], "Body");
}

// ---- blocks → typ → blocks ----------------------------------------------------

#[test]
fn rich_document_should_round_trip_through_typst() {
    let d = doc(vec![
        Node::new(kind::HEADING).attr("level", 1).with(vec![text("Title "), marked("x", &[mark::ITALIC])]),
        para(vec![
            text("Mix "),
            marked("bold", &[mark::BOLD]),
            text(" "),
            marked("both", &[mark::BOLD, mark::ITALIC]),
            text(", "),
            marked("code()", &[mark::CODE]),
            text(", "),
            Node::text("a link", vec![Mark::link("https://typst.app")]),
            text(" and "),
            Node::text("https://example.com", vec![Mark::link("https://example.com")]),
            text(" plus "),
            Node::new(kind::MATH_INLINE).attr("src", "x^2"),
            Node::new(kind::HARD_BREAK),
            text("next line with "),
            marked("under", &[mark::UNDERLINE]),
            text(" and "),
            marked("struck", &[mark::STRIKE]),
            text("."),
        ]),
        Node::new(kind::ORDERED_LIST).attr("start", 3).with(vec![
            Node::new(kind::LIST_ITEM).with(vec![para(vec![text("three")])]),
            Node::new(kind::LIST_ITEM).with(vec![
                para(vec![text("four")]),
                Node::new(kind::BULLET_LIST).with(vec![Node::new(kind::LIST_ITEM)
                    .with(vec![para(vec![text("nested")])])]),
            ]),
        ]),
        Node::new(kind::TASK_LIST).with(vec![
            Node::new(kind::TASK_ITEM).attr("checked", false).with(vec![para(vec![text("todo")])]),
            Node::new(kind::TASK_ITEM).attr("checked", true).with(vec![para(vec![text("done")])]),
        ]),
        Node::new(kind::BLOCKQUOTE).with(vec![para(vec![text("Quoted.")])]),
        Node::new(kind::CODE_BLOCK).attr("language", "rust").with(vec![text("fn main() {\n    let x = `a`;\n}")]),
        Node::new(kind::HORIZONTAL_RULE),
        Node::new(kind::MATH_BLOCK).attr("src", "sum_(i=0)^n i"),
        Node::new(kind::FUNCTION_BLOCK)
            .attr("name", "figure")
            .attr("args", serde_json::json!([{ "name": "caption", "value": "[A table]" }]))
            .attr("hasBody", true)
            .with(vec![para(vec![text("Figure body")])]),
        Node::new(kind::FUNCTION_BLOCK)
            .attr("name", "v")
            .attr("args", serde_json::json!([{ "name": null, "value": "1em" }]))
            .attr("hasBody", false),
        Node::new(kind::RAW_TYPST).attr("source", "#set text(fill: blue)\n#let x = 1"),
    ]);
    assert_blocks_round_trip(&d);
    render(&typ(&d));
}

// ---- typ → blocks → typ (semantic) -----------------------------------------------

#[test]
fn typical_document_should_render_identically_after_round_trip() {
    assert_typst_round_trip(
        r#"#set page(width: 12cm, height: auto)
#set heading(numbering: "1.")
= Introduction
This is *strong*, _emph_ and `code`. An escaped \@ sign and a #box[box].

- one
  - nested *x*
- two

+ first
+ second

#quote(block: true)[
  To be or not to be.
]

$ a^2 + b^2 = c^2 $

```python
print("hi")
```

#figure(caption: [Caption])[
  #rect(width: 2cm)
]
#line(length: 100%)
Ending -- with shorthands... and "quotes".
"#,
    );
}

#[test]
fn template_document_should_round_trip() {
    let source = r#"#import "@local/tpl:0.1.0": conf
#show: conf.with(title: [Hello])

Body text.
"#;
    let blocks = from_typst(source);
    let template: Template =
        serde_json::from_value(blocks.attrs["template"].clone()).expect("template detected");
    assert_eq!(template.name, "conf");
    assert_eq!(template.args, vec![FnArg::named("title", "[Hello]")]);
    let again = from_typst(&typ(&blocks));
    assert_eq!(again, blocks);
}

#[test]
fn unknown_syntax_should_be_kept_as_raw_typst() {
    let source = "#for i in range(3) [Item #i ]\n\nText with #emoji.face inline.\n";
    let blocks = from_typst(source);
    assert_eq!(blocks.content[0].kind, kind::RAW_TYPST);
    assert!(blocks.content[1].content.iter().any(|n| n.kind == kind::RAW_INLINE));
    assert_typst_round_trip(source);
}

#[test]
fn task_list_should_import_from_bracket_syntax() {
    let blocks = from_typst("- [ ] buy milk\n- [x] write spike\n");
    let list = &blocks.content[0];
    assert_eq!(list.kind, kind::TASK_LIST);
    assert_eq!(list.content[1].attrs["checked"], true);
    assert_eq!(list.content[0].content[0].content[0].text.as_deref(), Some("buy milk"));
}

// ---- property test ----------------------------------------------------------------

mod property {
    use super::*;
    use proptest::prelude::*;

    fn arb_text() -> impl Strategy<Value = String> {
        // Words drawn from tricky characters; single spaces between words
        // (Typst collapses whitespace, so runs of spaces are normalized).
        let word = prop::collection::vec(
            prop::sample::select(vec![
                'a', 'b', 'Z', '1', '9', '.', '-', '+', '=', '/', '*', '_', '#', '$', '[', ']',
                '<', '>', '@', '~', '`', '\\', '"', '\'', ':', 'h', '(', ')', 'ä', '中', '\u{a0}', '–',
            ]),
            1..6,
        )
        .prop_map(|chars| chars.into_iter().collect::<String>());
        prop::collection::vec(word, 1..5).prop_map(|words| words.join(" "))
    }

    fn arb_marks() -> impl Strategy<Value = Vec<&'static str>> {
        prop::sample::subsequence(vec![mark::BOLD, mark::ITALIC, mark::UNDERLINE, mark::STRIKE], 0..3)
    }

    fn arb_paragraph() -> impl Strategy<Value = Node> {
        prop::collection::vec((arb_text(), arb_marks()), 1..5).prop_map(|runs| {
            let mut content: Vec<Node> = Vec::new();
            for (text, marks) in runs {
                let node = marked(&text, &marks);
                // Merge adjacent runs with equal marks, as ProseMirror does.
                match content.last_mut() {
                    Some(Node { text: Some(existing), marks, .. }) if *marks == node.marks => {
                        existing.push_str(&text);
                    }
                    _ => content.push(node),
                }
            }
            para(content)
        })
    }

    /// Typst trims spaces at the edges of a paragraph and of strong/emph.
    fn normalizable(p: &Node) -> bool {
        let first = p.content.first().and_then(|n| n.text.as_deref()).unwrap_or("");
        let last = p.content.last().and_then(|n| n.text.as_deref()).unwrap_or("");
        !first.starts_with(' ') && !last.ends_with(' ')
    }

    proptest! {
        // Case count: PROPTEST_CASES (default 256).
        #[test]
        fn paragraphs_should_round_trip(p in arb_paragraph().prop_filter("edges", normalizable)) {
            let d = doc(vec![p]);
            let source = typ(&d);
            let imported = from_typst(&source);
            prop_assert_eq!(imported, d, "via:\n{}", source);
        }
    }
}

// ---- Tiptap interop ---------------------------------------------------------------

/// JSON that went through the Tiptap schema (written by `bun test` in
/// `packages/editor`) must serialize to exactly the same Typst as the
/// importer's original output. Skipped if `bun test` has not run yet.
#[test]
fn tiptap_output_should_serialize_like_the_original() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/editor/test/fixtures");
    let Ok(entries) = std::fs::read_dir(root.join("tiptap-out")) else {
        eprintln!("skipped: run `bun test` in packages/editor first");
        return;
    };
    let mut checked = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let read = |path: std::path::PathBuf| -> Node {
            serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json")
        };
        let original = read(root.join(&name));
        let through_tiptap = read(entry.path());
        assert_eq!(typ(&through_tiptap), typ(&original), "{name:?}");
        checked += 1;
    }
    assert!(checked > 0);
}

// ---- style marks (colour, highlight, small caps, sub/superscript) ----------

fn first_text_marks(source: &str) -> Vec<Mark> {
    let blocks = from_typst(source);
    let para = &blocks.content[0];
    para.content.iter().find(|n| n.kind == kind::TEXT).map_or_default(|n| n.marks.clone())
}

#[test]
fn importer_should_read_a_coloured_text_call_as_a_colour_mark() {
    assert_eq!(first_text_marks("#text(purple)[hello]"), vec![Mark::with_attr(mark::COLOR, "color", "purple")]);
}

#[test]
fn importer_should_read_a_fill_argument_as_a_colour_mark() {
    assert_eq!(
        first_text_marks("#text(fill: rgb(\"#ff0000\"))[hello]"),
        vec![Mark::with_attr(mark::COLOR, "color", "rgb(\"#ff0000\")")]
    );
}

#[test]
fn importer_should_keep_a_sized_text_call_as_raw_typst() {
    let blocks = from_typst("a #text(12pt)[hello] b");
    assert!(blocks.content[0].content.iter().any(|n| n.kind == kind::RAW_INLINE && n.attrs.get("source").and_then(|v| v.as_str()) == Some("#text(12pt)[hello]")));
}

#[test]
fn importer_should_read_highlight_smallcaps_sub_and_super_as_marks() {
    assert_eq!(first_text_marks("#highlight[a]"), vec![Mark::new(mark::HIGHLIGHT)]);
    assert_eq!(first_text_marks("#highlight(fill: aqua)[a]"), vec![Mark::with_attr(mark::HIGHLIGHT, "fill", "aqua")]);
    assert_eq!(first_text_marks("#smallcaps[a]"), vec![Mark::new(mark::SMALLCAPS)]);
    assert_eq!(first_text_marks("#sub[a]"), vec![Mark::new(mark::SUB)]);
    assert_eq!(first_text_marks("#super[a]"), vec![Mark::new(mark::SUPER)]);
}

#[test]
fn serializer_should_write_style_marks_as_calls() {
    let colored = Node::text("hi", vec![Mark::with_attr(mark::COLOR, "color", "purple")]);
    let filled = Node::text("x", vec![Mark::with_attr(mark::HIGHLIGHT, "fill", "aqua")]);
    let source = typ(&doc(vec![para(vec![colored, text(" "), filled, text(" "), marked("y", &[mark::SUPER])])]));
    assert_eq!(source.trim_end(), "#text(purple)[hi] #highlight(fill: aqua)[x] #super[y]");
}

#[test]
fn style_marks_should_round_trip_through_typst() {
    assert_typst_round_trip(
        "Plain #text(purple)[coloured *bold*] and #highlight[marked], #smallcaps[Caps], H#sub[2]O, x#super[2], #text(fill: rgb(\"#1e88e5\"))[blue].",
    );
}

#[test]
fn adjacent_runs_in_different_colours_should_stay_apart() {
    let red = Node::text("a", vec![Mark::with_attr(mark::COLOR, "color", "red")]);
    let blue = Node::text("b", vec![Mark::with_attr(mark::COLOR, "color", "blue")]);
    assert_blocks_round_trip(&doc(vec![para(vec![red, blue])]));
}

fn template_of(d: &mycel_doc_model::Node) -> Option<Template> {
    d.attrs.get("template").and_then(|value| serde_json::from_value(value.clone()).ok())
}

#[test]
fn importer_should_keep_a_set_rule_between_import_and_show_in_the_preamble() {
    let source = "#import \"@preview/ilm:1.4.1\": *\n#set text(lang: \"en\")\n#show: ilm.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a header");
    assert_eq!((template.name.as_str(), template.import_at), ("ilm", 0));
    assert_eq!(template.preamble, vec!["#set text(lang: \"en\")".to_string()]);
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_find_the_template_import_among_other_setup() {
    let source = "#import \"@preview/cetz:0.4.2\": canvas, draw\n// The template\n#import \"@preview/bamdone:0.1.0\": aiaa\n\n#let authors = ([A], [B]) // both\n#show heading: set text(blue)\n#show: aiaa.with(\n  authors: authors,\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a header");
    assert_eq!((template.package.as_str(), template.import_at), ("@preview/bamdone:0.1.0", 2));
    assert_eq!(template.preamble[2..], ["", "#let authors = ([A], [B]) // both", "#show heading: set text(blue)"]);
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_prefer_the_show_rule_with_arguments() {
    let source = "#import \"@preview/ifac:0.1.0\": ifacconf, ifacconf-rules\n#show: ifacconf-rules\n#show: ifacconf.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a header");
    assert_eq!((template.name.as_str(), template.preamble.as_slice()), ("ifacconf", ["#show: ifacconf-rules".to_string()].as_slice()));
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_not_take_a_let_bound_or_builtin_show_for_a_template() {
    // A `#let` shadows the import: the template is the document's own.
    let shadowed = "#import \"@preview/x:0.1.0\": *\n#let conf(body) = body\n#show: conf.with()\n\nBody\n";
    let own = template_of(&mycel_doc_model::from_typst(shadowed)).expect("the document's own template");
    assert_eq!((own.package.as_str(), own.preamble.len()), ("", 2));
    assert_eq!(typ(&mycel_doc_model::from_typst(shadowed)), "#import \"@preview/x:0.1.0\": *\n#let conf(body) = body\n#show: conf\n\nBody\n");
    let builtin = "#import \"@preview/cetz:0.4.2\": *\n#show: columns.with(2)\n\nBody\n";
    assert!(template_of(&mycel_doc_model::from_typst(builtin)).is_none());
}

#[test]
fn importer_should_stop_the_header_at_the_first_content() {
    let source = "#import \"@preview/x:0.1.0\": tpl\n= Heading\n#show: tpl.with(a: 1)\n";
    assert!(template_of(&mycel_doc_model::from_typst(source)).is_none());
}

#[test]
fn importer_should_find_a_template_behind_a_bare_module_import() {
    let source = "#import \"@preview/charged-ieee:0.1.4\"\n#show: charged-ieee.ieee.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!(
        (template.module.as_deref(), template.name.as_str(), template.items.len()),
        (Some("charged-ieee"), "ieee", 0)
    );
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_find_a_template_behind_an_aliased_import() {
    let source = "#import \"@preview/charged-ieee:0.1.4\" as ieee-tpl\n#show: ieee-tpl.styles.ieee.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!((template.module.as_deref(), template.name.as_str()), (Some("ieee-tpl"), "styles.ieee"));
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_find_a_template_behind_an_imported_submodule() {
    let source = "#import \"template.typ\": tpl\n#show: tpl.thesis\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!((template.module, template.name.as_str()), (None, "tpl.thesis"));
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_not_take_a_module_itself_as_the_template() {
    let source = "#import \"template.typ\"\n#show: template\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_none());
}

#[test]
fn importer_should_not_take_a_path_through_a_let_binding_as_the_template() {
    let source = "#import \"template.typ\"\n#let template = (thesis: x => x)\n#show: template.thesis\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_none());
}

#[test]
fn template_behind_a_module_should_render_like_the_source() {
    // A local module with a template function, used through an alias.
    let mut engine = mycel_world::Engine::new();
    engine.world.set_file("/tpl.typ", b"#let conf(title: none, doc) = { set text(fill: blue); title; doc }".to_vec()).expect("file");
    let source = "#import \"tpl.typ\" as t\n#show: t.conf.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_some());
    let once = typ(&d);
    engine.world.set_main(source);
    let original = engine.compile();
    engine.world.set_main(&once);
    let again = engine.compile();
    assert!(original.ok && again.ok, "{:?}", again.diagnostics);
    assert_eq!(again.pages, original.pages);
}

#[test]
fn importer_should_read_an_aliased_import_with_items() {
    let source = "#import \"@preview/polylux:0.4.0\": *\n#import \"@preview/clearly-hm:0.1.1\" as hm: *\n#show: hm.setup.with(\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!(
        (template.package.as_str(), template.module.as_deref(), template.name.as_str()),
        ("@preview/clearly-hm:0.1.1", Some("hm"), "setup")
    );
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_not_resolve_a_path_through_a_wildcard_import() {
    let source = "#import \"@preview/polylux:0.4.0\": *\n#show: hm.setup\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_none());
}

#[test]
fn importer_should_read_a_closure_show_rule_as_the_template() {
    let source = "#import \"@preview/exm:0.1.0\": *\n#show: doc => exam(\n  doc,\n  title: [T],\n)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!(template.name, "exam");
    assert_eq!(template.args, vec![FnArg::named("title", "[T]")]);
    assert_eq!(template.closure, Some(mycel_doc_model::Closure { param: "doc".into(), at: 0 }));
    assert_eq!(typ(&d), source);
}

#[test]
fn closure_template_should_keep_the_body_last_and_take_new_arguments_before_it() {
    let source = "#import \"tpl.typ\" as t\n#show: it => t.conf(it)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    let mut template = template_of(&d).expect("a template header");
    assert_eq!((template.module.as_deref(), template.name.as_str()), (Some("t"), "conf"));
    assert_eq!(typ(&d), source);
    // The options form adds an argument: the body stays last.
    template.args.push(FnArg::named("title", "[T]"));
    template.closure = Some(mycel_doc_model::Closure { param: "it".into(), at: 1 });
    let mut edited = d;
    edited.attrs.insert("template".into(), serde_json::to_value(&template).expect("json"));
    assert!(typ(&edited).starts_with("#import \"tpl.typ\" as t\n#show: it => t.conf(\n  title: [T],\n  it,\n)\n"));
}

#[test]
fn importer_should_not_read_a_closure_that_uses_its_body_twice_or_not_plainly() {
    for show in [
        "doc => conf(doc, extra: doc)",
        "doc => conf(title: [#doc])",
        "doc => conf(doc)[more]",
        "(doc, x) => conf(doc)",
        "doc => doc.conf(doc)",
        "doc => { conf(doc) }",
    ] {
        let source = format!("#import \"@preview/x:0.1.0\": conf\n#show: {show}\n\nBody\n");
        let d = mycel_doc_model::from_typst(&source);
        assert!(template_of(&d).is_none(), "{show}");
        assert_eq!(typ(&d), source, "{show}");
    }
}

#[test]
fn closure_template_should_render_like_the_source() {
    let mut engine = mycel_world::Engine::new();
    engine.world.set_file("/tpl.typ", b"#let conf(title: none, doc) = { set text(fill: blue); title; doc }".to_vec()).expect("file");
    let source = "#import \"tpl.typ\": conf\n#show: body => conf(title: [T], body)\n\nBody\n";
    let d = mycel_doc_model::from_typst(source);
    assert!(template_of(&d).is_some_and(|t| t.closure.is_some()));
    let once = typ(&d);
    assert_eq!(once, "#import \"tpl.typ\": conf\n#show: body => conf(\n  title: [T],\n  body,\n)\n\nBody\n");
    engine.world.set_main(source);
    let original = engine.compile();
    engine.world.set_main(&once);
    let again = engine.compile();
    assert!(original.ok && again.ok, "{:?}", again.diagnostics);
    assert_eq!(again.pages, original.pages);
}

#[test]
fn template_header_should_keep_the_comments_around_its_arguments() {
    let source = "#import \"@preview/x:1.0.0\": conf\n#show: conf.with(\n  // doctype: \"master\",\n  twoside: true,  // print both sides\n  info: (\n    t: \"x\",\n    // inner\n  ),\n  // tail\n)\n\nBody\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("template");
    assert_eq!(template.args[0].comments, vec!["// doctype: \"master\",".to_string()]);
    assert_eq!(template.args[0].note.as_deref(), Some("  // print both sides"));
    assert_eq!(template.args_end, vec!["// tail".to_string()]);
    assert_eq!(typ(&d), source);
}

#[test]
fn template_header_should_keep_a_multi_line_string_argument_unchanged() {
    let source = "#import \"@preview/x:1.0.0\": conf\n#show: conf.with(\n  title: \"An XMU Thesis\nPowered by Typst\",\n)\n\nBody\n";
    let once = typ(&from_typst(source));
    assert_eq!(once, source);
    assert_eq!(typ(&from_typst(&once)), once);
}

#[test]
fn closure_template_should_keep_comments_above_its_body() {
    let source = "#import \"@preview/x:1.0.0\": conf\n#show: doc => conf(\n  title: [T],\n  // the body\n  doc,\n)\n\nBody\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("template");
    assert_eq!(template.args_end, vec!["// the body".to_string()]);
    assert_eq!(typ(&d), "#import \"@preview/x:1.0.0\": conf\n#show: doc => conf(\n  title: [T],\n  doc,\n  // the body\n)\n\nBody\n");
}

const CLASS_TPL: &[u8] = b"#let documentclass(title: none, twoside: false) = (\n  doc: body => { set text(fill: blue); body },\n  cover: () => [Cover: #title],\n  mainmatter: body => { set heading(numbering: \"1.\"); body },\n)";

#[test]
fn importer_should_read_a_documentclass_let_and_its_show_as_the_template() {
    let source = "#import \"tpl.typ\": documentclass\n\n#let (\n  // layout\n  doc, mainmatter,\n  cover,\n) = documentclass(\n  // twoside: true,\n  title: [T], // the title\n)\n\n// settings\n#show: doc\n\n#cover()\n\n#show: mainmatter\n\n= Intro\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("template");
    assert_eq!(template.name, "documentclass");
    assert_eq!(template.args, vec![FnArg { comments: vec!["// twoside: true,".into()], note: Some(" // the title".into()), ..FnArg::named("title", "[T]") }]);
    let class = template.class.as_ref().expect("class");
    assert_eq!(class.pattern, "(\n  // layout\n  doc, mainmatter,\n  cover,\n)");
    assert_eq!(class.show, "doc");
    assert_eq!(template.preamble, vec!["", "", "// settings"]);
    assert_eq!((template.import_at, class.at), (0, 1));
    assert_eq!(typ(&d), source);

    let mut engine = mycel_world::Engine::new();
    engine.world.set_file("/tpl.typ", CLASS_TPL.to_vec()).expect("file");
    engine.world.set_main(source);
    let original = engine.compile();
    assert!(original.ok, "{:?}", original.diagnostics);
}

#[test]
fn documentclass_template_should_keep_show_arguments_and_take_new_call_arguments() {
    let source = "#import \"@preview/x:1.0.0\": *\n#let (doc, cover) = documentclass(title: [T])\n#show: doc.with(fix-cjk: true)\n\nBody\n";
    let mut d = from_typst(source);
    let mut template = template_of(&d).expect("template");
    assert_eq!(template.class.as_ref().map(|class| class.show.as_str()), Some("doc.with(fix-cjk: true)"));
    template.args.push(FnArg::named("twoside", "true"));
    d.attrs.insert("template".into(), serde_json::to_value(&template).expect("json"));
    assert_eq!(
        typ(&d),
        "#import \"@preview/x:1.0.0\": *\n#let (doc, cover) = documentclass(\n  title: [T],\n  twoside: true,\n)\n#show: doc.with(fix-cjk: true)\n\nBody\n"
    );
}

#[test]
fn importer_should_not_read_a_let_that_is_not_an_imported_call_as_a_class() {
    for source in [
        // A local function.
        "#import \"@preview/x:1.0.0\": conf\n#let mk() = (doc: x => x)\n#let (doc,) = mk()\n#show: doc\n\nBody\n",
        // Not a destructuring.
        "#import \"@preview/x:1.0.0\": *\n#let doc = conf.with(title: [T])\n#show: doc\n\nBody\n",
        // The `#let` is rebound before the show.
        "#import \"@preview/x:1.0.0\": *\n#let (doc, cover) = documentclass()\n#let doc = x => x\n#show: doc\n\nBody\n",
    ] {
        assert!(template_of(&from_typst(source)).is_none(), "{source}");
    }
}

// ---- tables -------------------------------------------------------------------

fn cell(kind: &str, s: &str) -> Node {
    Node::new(kind).with(vec![para(if s.is_empty() { vec![] } else { vec![text(s)] })])
}

fn row(kind: &str, cells: &[&str]) -> Node {
    Node::new(kind::TABLE_ROW).with(cells.iter().map(|s| cell(kind, s)).collect())
}

#[test]
fn importer_should_read_a_table_with_header_and_named_arguments_as_a_table_block() {
    let source = "#table(\n  columns: (1fr, auto),\n  stroke: 0.5pt + luma(200),\n  table.header(\n    [*A*], [B],\n  ),\n  [1], [2],\n  [3], [4],\n)\n";
    let d = from_typst(source);
    let table = &d.content[0];
    assert_eq!(table.kind, kind::TABLE);
    assert_eq!(table.attrs["columns"], serde_json::json!(["1fr", "auto"]));
    assert_eq!(table.content.len(), 3);
    assert_eq!(table.content[0].content[0].kind, kind::TABLE_HEADER);
}

#[test]
fn table_should_render_identically_after_round_trip() {
    assert_typst_round_trip(
        "#table(\n  columns: (1fr, auto, auto),\n  stroke: 0.5pt + luma(200),\n  inset: 8pt,\n  table.header(\n    [*Method*], [*Precision*], [*F1*],\n  ),\n  [Baseline], [0.72], [0.70],\n  table.cell(colspan: 2)[*Ours*], [*0.90*],\n)\n",
    );
    assert_typst_round_trip("#table(columns: 2, table.header[a][b], [1], [2])\n");
    assert_typst_round_trip("#table(columns: 3, table.cell(rowspan: 2, colspan: 2)[a], [b], [c], [d], [e], [f])\n");
    assert_typst_round_trip("#table(\n  columns: 1,\n  [one\n\n  two],\n)\n");
}

#[test]
fn table_block_should_round_trip_through_typst() {
    let table = Node::new(kind::TABLE)
        .attr("columns", 3)
        .attr("args", serde_json::to_value(vec![FnArg::named("align", "center")]).unwrap())
        .with(vec![
            row(kind::TABLE_HEADER, &["Name", "Value", "Note"]),
            row(kind::TABLE_CELL, &["- a", "= b", "x ] y"]),
            row(kind::TABLE_CELL, &["", "#c", "1. d"]),
        ]);
    assert_blocks_round_trip(&doc(vec![table]));
}

#[test]
fn serializer_should_write_one_line_per_table_row() {
    let table = Node::new(kind::TABLE)
        .attr("columns", 2)
        .with(vec![row(kind::TABLE_HEADER, &["A", "B"]), row(kind::TABLE_CELL, &["1", ""])]);
    assert_eq!(typ(&doc(vec![table])), "#table(\n  columns: 2,\n  table.header([A], [B]),\n  [1], [],\n)\n");
}

#[test]
fn serializer_should_fit_listed_column_sizes_to_the_rows() {
    let table = Node::new(kind::TABLE)
        .attr("columns", serde_json::json!(["1fr", "2fr", "auto"]))
        .with(vec![row(kind::TABLE_CELL, &["a", "b"])]);
    assert_eq!(typ(&doc(vec![table])), "#table(\n  columns: (1fr, 2fr),\n  [a], [b],\n)\n");
}

#[test]
fn serializer_should_pad_a_short_table_row() {
    let table = Node::new(kind::TABLE)
        .attr("columns", 2)
        .with(vec![row(kind::TABLE_CELL, &["a", "b"]), row(kind::TABLE_CELL, &["c"])]);
    assert_eq!(typ(&doc(vec![table])), "#table(\n  columns: 2,\n  [a], [b],\n  [c], [],\n)\n");
}

#[test]
fn serializer_should_record_a_span_for_each_table_cell() {
    let table = Node::new(kind::TABLE)
        .attr("columns", 2)
        .with(vec![row(kind::TABLE_CELL, &["a", "bc"])]);
    let out = to_typst(&doc(vec![table])).unwrap();
    let span = |path: &[usize]| out.spans.iter().find(|s| s.path == path).unwrap();
    assert_eq!(&out.source[span(&[0, 0, 1]).start..span(&[0, 0, 1]).end], "[bc]");
    assert_eq!(&out.source[span(&[0, 0, 1, 0]).start..span(&[0, 0, 1, 0]).end], "bc");
}

#[test]
fn importer_should_keep_tables_the_block_cannot_hold_as_function_blocks() {
    for source in [
        "#table(columns: 2, [a], [b], table.hline(), [c], [d])\n",
        "#table(columns: 2, table.cell(rowspan: 2)[a], [b])\n",
        "#table(columns: 2, [a], table.cell(colspan: 2)[b], [c])\n",
        "#table(columns: 2, table.cell(x: 1)[a], [b])\n",
        "#table(columns: 2, ..cells)\n",
        "#table(columns: 2, [a])[b]\n",
        "#table([a], [b])\n",
        "#table(columns: 2, [a], [b], [c])\n",
        "#table(columns: 2, $x$, [b])\n",
        "#table(columns: (auto,) * 2, [a], [b])\n",
        "#table(columns: 2, [- a], [b])\n",
        "#table(columns: 2, [a], table.header([h], [i]))\n",
        "#table(columns: 2, table.header(repeat: false, [h], [i]), [a], [b])\n",
    ] {
        let d = from_typst(source);
        assert_ne!(d.content[0].kind, kind::TABLE, "{source}");
        assert_eq!(typ(&d), source, "changed on the way: {source}");
    }
}

#[test]
fn importer_should_not_read_a_table_with_comments_as_a_table_block() {
    let d = from_typst("#table(\n  columns: 2,\n  // note\n  [a], [b],\n)\n");
    assert_ne!(d.content[0].kind, kind::TABLE);
}

#[test]
fn serializer_should_not_pad_columns_a_rowspan_covers() {
    let tall = Node::new(kind::TABLE_CELL).attr("rowspan", 2).with(vec![para(vec![text("a")])]);
    let table = Node::new(kind::TABLE).attr("columns", 2).with(vec![
        Node::new(kind::TABLE_ROW).with(vec![tall, cell(kind::TABLE_CELL, "b")]),
        row(kind::TABLE_CELL, &["c"]),
    ]);
    assert_eq!(typ(&doc(vec![table])), "#table(\n  columns: 2,\n  table.cell(rowspan: 2)[a], [b],\n  [c],\n)\n");
}

#[test]
fn table_cell_ending_in_a_line_break_should_round_trip() {
    let broken = Node::new(kind::TABLE_CELL).with(vec![para(vec![text("a"), Node::new(kind::HARD_BREAK)])]);
    let split = Node::new(kind::TABLE_CELL)
        .with(vec![para(vec![text("b"), Node::new(kind::HARD_BREAK), text("c")])]);
    let table =
        Node::new(kind::TABLE).attr("columns", 2).with(vec![Node::new(kind::TABLE_ROW).with(vec![broken, split])]);
    let d = doc(vec![table]);
    render(&typ(&d));
    assert_blocks_round_trip(&d);
}

// ---- patterns from Typst's manual (0.15) ------------------------------------

#[test]
fn importer_should_read_a_template_the_document_defines() {
    let source = "#let conf(title: none, doc) = {\n  set text(size: 12pt)\n  doc\n}\n#show: conf.with(\n  title: [Paper],\n)\n\n= Intro\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("a template header");
    assert_eq!((template.package.as_str(), template.name.as_str()), ("", "conf"));
    assert_eq!(template.preamble.len(), 1);
    assert_eq!(d.content[0].kind.as_str(), kind::HEADING);
    assert_eq!(typ(&d), source);
    assert_typst_round_trip(source);
}

#[test]
fn importer_should_read_a_closure_over_a_template_the_document_defines() {
    let source = "#let conf(title, doc) = {\n  set par(justify: true)\n  doc\n}\n#show: doc => conf(\n  [Paper title],\n  doc,\n)\n\nBody\n";
    let d = from_typst(source);
    assert_eq!(template_of(&d).map(|t| t.name), Some("conf".to_owned()));
    assert_eq!(typ(&d), source);
}

#[test]
fn importer_should_not_take_a_value_binding_for_a_template() {
    let source = "#let conf = text.with(red)\n#show: conf\n\nBody\n";
    assert!(template_of(&from_typst(source)).is_none());
}

#[test]
fn importer_should_keep_a_method_call_on_a_value_raw() {
    let source = "#counter(heading).update(0)\n#set heading(numbering: \"A.1\")\n\n= Appendix\n";
    let d = from_typst(source);
    assert_eq!(d.content[0].kind.as_str(), kind::RAW_TYPST);
    assert_eq!(typ(&d), source);
}

#[test]
fn horizontal_rules_should_be_dividers_unless_read_as_lines() {
    let d = doc(vec![para(vec![text("A")]), Node::new(kind::HORIZONTAL_RULE), para(vec![text("B")])]);
    assert_eq!(typ(&d), "A\n\n#divider()\n\nB\n");
    assert_blocks_round_trip(&d);
    let lines = "A\n\n#line(length: 100%)\n\nB\n";
    let imported = from_typst(lines);
    assert_eq!(imported.content[1].kind.as_str(), kind::HORIZONTAL_RULE);
    assert_eq!(typ(&imported), lines);
    assert_typst_round_trip("A\n\n#divider()\n\nB\n");
}

#[test]
fn importer_should_read_a_heading_call_as_a_heading() {
    let source = "#heading(numbering: none)[Abstract] <abstract>\n\n#set heading(numbering: \"1.\")\n\n#heading(level: 2, outlined: false)[Not in the outline]\n\nText\n";
    let d = from_typst(source);
    let (first, second) = (&d.content[0], &d.content[2]);
    assert_eq!((first.kind.as_str(), first.u64_attr("level"), first.str_attr("label")), (kind::HEADING, Some(1), Some("<abstract>")));
    assert_eq!((second.kind.as_str(), second.u64_attr("level")), (kind::HEADING, Some(2)));
    assert_eq!(typ(&d), source);
    assert_typst_round_trip(source);
}

#[test]
fn importer_should_read_title_calls_as_title_blocks() {
    let source = "#set document(title: [A paper])\n\n#title()\n\nText\n\n#title[Its *own* title] <top>\n";
    let d = from_typst(source);
    let (bare, own) = (&d.content[1], &d.content[3]);
    assert_eq!((bare.kind.as_str(), bare.content.len()), (kind::TITLE, 0));
    assert_eq!((own.kind.as_str(), own.str_attr("label")), (kind::TITLE, Some("<top>")));
    assert_eq!(typ(&d), source);
    assert_typst_round_trip(source);
}

#[test]
fn title_calls_the_editor_cannot_hold_should_stay_calls() {
    for source in ["#title[]\n", "#title[\n  Two\n\n  paragraphs\n]\n", "#title(auto)\n", "#title([A], [B])\n"] {
        let d = from_typst(source);
        assert_ne!(d.content[0].kind.as_str(), kind::TITLE, "{source}");
        assert_eq!(typ(&d), source);
    }
}

#[test]
fn a_title_block_should_write_its_text_or_the_documents_title() {
    let mut d = from_typst("#title()\n");
    d.content[0].content.push(Node::text("Mine", Vec::new()));
    assert_eq!(typ(&d), "#title[Mine]\n");
    d.content[0].content.clear();
    assert_eq!(typ(&d), "#title()\n");
}

#[test]
fn heading_calls_should_write_a_changed_level() {
    let mut d = from_typst("#heading(numbering: none)[Abstract]\n");
    d.content[0].attrs.insert("level".into(), 3.into());
    assert_eq!(typ(&d), "#heading(level: 3, numbering: none)[Abstract]\n");
    let mut d = from_typst("#heading(level: 2, numbering: none)[Abstract]\n");
    d.content[0].attrs.insert("level".into(), 1.into());
    assert_eq!(typ(&d), "#heading(level: 1, numbering: none)[Abstract]\n");
}

#[test]
fn importer_should_read_quotes_with_their_arguments() {
    let source = "#set quote(block: true)\n\n#quote(attribution: [Plato])[\n  I know that I know nothing.\n]\n\nSaid #quote[nothing] inline.\n\n#quote(attribution: [Plato])[One line.]\n";
    let d = from_typst(source);
    assert_eq!(d.content[1].kind.as_str(), kind::BLOCKQUOTE);
    assert_eq!(d.content[3].kind.as_str(), kind::BLOCKQUOTE);
    assert_eq!(d.content[2].kind.as_str(), kind::PARAGRAPH);
    assert_eq!(typ(&d), source);
    assert_typst_round_trip(source);
}

#[test]
fn importer_should_read_a_bodyless_web_link_as_a_link() {
    let source = "See #link(\"https://typst.app\") and #link(\"mailto:a@b.c\").\n";
    let d = from_typst(source);
    let link = &d.content[0].content[1];
    assert_eq!((link.text.as_deref(), link.marks.first().and_then(Mark::href)), (Some("https://typst.app"), Some("https://typst.app")));
    assert_eq!(d.content[0].content[3].kind.as_str(), kind::RAW_INLINE);
    assert_typst_round_trip(source);
}

#[test]
fn a_quote_with_empty_arguments_should_be_mycels_block_quote() {
    // An editor may hold `[]` for a quote that has no arguments.
    let quote = Node::new(kind::BLOCKQUOTE).attr("args", serde_json::json!([])).with(vec![para(vec![text("Q")])]);
    assert_eq!(typ(&doc(vec![quote])), "#quote(block: true)[\n  Q\n]\n");
    // A bare `#quote[..]` on its own line stays a call, as it was.
    let source = "#quote[\n  Q\n]\n";
    assert_eq!(from_typst(source).content[0].kind.as_str(), kind::FUNCTION_BLOCK);
}

#[test]
fn importer_should_lift_the_headers_document_metadata() {
    // Typst's tutorial (§2.4.5): the title is metadata the template reads.
    let source = "#import \"conf.typ\": conf\n#set document(title: [Glacier Flow], author: \"T. Tungsten\")\n#show: conf.with(\n  abstract: [Hi],\n)\n\nBody\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("a header");
    let document = template.document.as_ref().expect("the metadata");
    let args: Vec<(Option<&str>, &str)> = document.args.iter().map(|a| (a.name.as_deref(), a.value.as_str())).collect();
    assert_eq!(args, [(Some("title"), "[Glacier Flow]"), (Some("author"), "\"T. Tungsten\"")]);
    assert_eq!(template.preamble, Vec::<String>::new());
    assert_eq!(typ(&d), source);
}

#[test]
fn document_metadata_should_go_back_to_its_place_in_the_setup() {
    let source = "#set document(\n  title: [T],\n  keywords: (\"a\", \"b\"),\n)\n#set text(lang: \"en\")\n#import \"@preview/charged-ieee:0.1.4\": ieee\n#show: ieee.with(\n  title: [T],\n)\n\nBody\n";
    let d = from_typst(source);
    let template = template_of(&d).expect("a header");
    assert_eq!((template.document.as_ref().map(|s| (s.at, s.multiline)), template.import_at), (Some((0, true)), 1));
    assert_eq!(typ(&d), source);
    // One with a comment on its line, or a condition, stays a setup line.
    let kept = "#import \"conf.typ\": conf\n#set document(title: [T]) // the title\n#show: conf\n\nBody\n";
    let d = from_typst(kept);
    assert!(template_of(&d).expect("a header").document.is_none());
    assert_eq!(typ(&d), kept);
}
