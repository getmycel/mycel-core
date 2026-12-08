//! The same sample document written by pandoc, LibreOffice and as Markdown
//! (`examples/import/sample.md` is the source of the other two): each converts to
//! Typst that compiles, with the same structure.
#![expect(clippy::expect_used, reason = "test helpers fail loudly by design")]

use mycel_convert::{Converted, Format, Options, convert};
use mycel_doc_model::{Node, kind, to_typst};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/import");

fn load(name: &str) -> Converted {
    let bytes = std::fs::read(format!("{FIXTURES}/{name}")).expect("fixture");
    let format = Format::from_name(name).expect("a known format");
    convert(format, &bytes, Options::default()).expect("converts")
}

fn typst(converted: &Converted) -> String {
    to_typst(&converted.doc).expect("serializes").source
}

/// Compiles the converted page with its files, plus `extra` files.
fn compile(converted: &Converted, extra: &[(&str, &[u8])]) -> mycel_world::CompileOutput {
    let mut engine = mycel_world::Engine::new();
    for file in &converted.files {
        engine.world.set_file(&format!("/{}", file.path), file.data.clone()).expect("file");
    }
    for (path, data) in extra {
        engine.world.set_file(&format!("/{path}"), data.to_vec()).expect("file");
    }
    engine.world.set_main(&typst(converted));
    engine.compile()
}

fn kinds(doc: &Node) -> Vec<String> {
    doc.content.iter().map(|n| n.kind.clone()).collect()
}

fn count(doc: &Node, wanted: &str) -> usize {
    doc.content.iter().map(|n| usize::from(n.kind == wanted) + count(n, wanted)).sum()
}

#[test]
fn pandoc_docx_should_compile() {
    let converted = load("pandoc.docx");
    let out = compile(&converted, &[]);
    assert!(out.ok, "{:?}", out.diagnostics);
}

#[test]
fn libreoffice_docx_should_compile() {
    let converted = load("libreoffice.docx");
    let out = compile(&converted, &[]);
    assert!(out.ok, "{:?}", out.diagnostics);
}

#[test]
fn markdown_should_compile_with_its_image_next_to_it() {
    let converted = load("sample.md");
    let logo = std::fs::read(format!("{FIXTURES}/logo.png")).expect("logo");
    let out = compile(&converted, &[("logo.png", &logo)]);
    assert!(out.ok, "{:?}", out.diagnostics);
}

#[test]
fn docx_should_carry_its_image_as_a_file() {
    let converted = load("libreoffice.docx");
    let logo = std::fs::read(format!("{FIXTURES}/logo.png")).expect("logo");
    let images: Vec<_> = converted.files.iter().filter(|f| f.path.starts_with("media/")).map(|f| &f.data).collect();
    assert_eq!(images, vec![&logo]);
}

#[test]
fn docx_should_bring_its_look_as_a_template() {
    let converted = load("libreoffice.docx");
    let template = converted.files.iter().find(|f| f.path == "template.typ").expect("a template");
    let template = String::from_utf8(template.data.clone()).expect("UTF-8");
    assert!(typst(&converted).starts_with("#import \"template.typ\": template\n#show: template\n"));
    // LibreOffice's body text is "Text Body", with space after paragraphs;
    // its Normal has none.
    assert!(template.contains("set par(leading: "), "{template}");
    assert!(!template.contains("spacing: 0pt"), "{template}");
}

#[test]
fn every_writer_should_give_the_same_block_structure() {
    let markdown = kinds(&load("sample.md").doc);
    // Both .docx files start with the front matter's title as a heading,
    // and Word has no task lists: the checkboxes become plain bullets.
    let as_docx = |mut kinds: Vec<String>| {
        kinds.insert(0, kind::HEADING.into());
        kinds.iter_mut().filter(|k| *k == kind::TASK_LIST).for_each(|k| *k = kind::BULLET_LIST.into());
        kinds
    };
    let expected = as_docx(markdown);
    // LibreOffice's title keeps its space above at the top of the first
    // page, as a `#v` before it.
    let mut libreoffice = kinds(&load("libreoffice.docx").doc);
    assert_eq!(libreoffice.first().map(String::as_str), Some(kind::RAW_TYPST));
    libreoffice.remove(0);
    // pandoc also writes the image's alt text as a caption below it.
    let mut pandoc = kinds(&load("pandoc.docx").doc);
    let caption = pandoc.iter().position(|k| k == kind::IMAGE).map(|i| i + 1);
    if let Some(caption) = caption {
        pandoc.remove(caption);
    }
    assert_eq!((&libreoffice, &pandoc), (&expected, &expected));
}

#[test]
fn docx_should_nest_the_indented_bullets() {
    let doc = load("libreoffice.docx").doc;
    // Two lists inside the second item, one top-level bullet list before the numbers.
    assert_eq!(count(&doc, kind::BULLET_LIST), 3);
}

#[test]
fn docx_should_keep_the_ordered_lists_start() {
    let typ = typst(&load("libreoffice.docx"));
    assert!(typ.contains("3. Three\n4. Four"), "{typ}");
}

#[test]
fn docx_should_read_bold_from_a_character_style() {
    let typ = typst(&load("libreoffice.docx"));
    assert!(typ.contains("*bold*, _italic_"), "{typ}");
}

#[test]
fn docx_should_keep_code_indentation() {
    let typ = typst(&load("libreoffice.docx"));
    assert!(typ.contains("fn main() {\n    println!"), "{typ}");
}

#[test]
fn docx_should_write_the_table_as_typst() {
    let typ = typst(&load("pandoc.docx"));
    assert!(typ.contains("table.header([Name], [Kind], [Count]),\n  [Oyster], [Gilled], [12],"), "{typ}");
}

#[test]
fn docx_should_read_the_title_from_its_properties() {
    assert_eq!(load("pandoc.docx").title.as_deref(), Some("Field notes"));
}

#[test]
fn markdown_should_read_the_front_matter_title() {
    assert_eq!(load("sample.md").title.as_deref(), Some("Field notes"));
}

#[test]
fn markdown_should_make_a_task_list() {
    let typ = typst(&load("sample.md"));
    assert!(typ.contains("- [x] Done task\n- [ ] Open task"), "{typ}");
}

#[test]
fn convert_should_fail_when_the_docx_is_not_a_zip() {
    assert!(convert(Format::Docx, b"not a zip", Options::default()).is_err());
}
