//! Print the Typst syntax tree of a file (or stdin): a debugging aid.
fn main() -> std::io::Result<()> {
    let text = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(path)?,
        None => std::io::read_to_string(std::io::stdin())?,
    };
    println!("{:#?}", typst_syntax::parse(&text));
    Ok(())
}
