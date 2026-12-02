//! Syntax highlighting for the editor's source fields, with Typst's own
//! grammar (`typst_syntax::highlight_html`), so colours match what the
//! compiler reads.

/// `source` as HTML: escaped text with tokens wrapped in
/// `<span class="typ-…">` (classes from `typst_syntax::Tag::css_class`),
/// inside one `<code>` element. `math` parses `source` as the inside of an
/// equation (a math block's `$ … $` body) instead of markup.
#[must_use]
pub fn highlight_html(source: &str, math: bool) -> String {
    let root = if math { typst_syntax::parse_math(source) } else { typst_syntax::parse(source) };
    typst_syntax::highlight_html(&root)
}

#[cfg(test)]
mod tests {
    use super::highlight_html;

    #[test]
    fn highlight_html_should_mark_a_function_call_and_its_arguments() {
        let html = highlight_html(r#"#figure(caption: [A], "x")"#, false);
        assert!(html.contains(r#"<span class="typ-func">figure</span>"#), "{html}");
        assert!(html.contains(r#"<span class="typ-str">&quot;x&quot;</span>"#), "{html}");
    }

    #[test]
    fn highlight_html_should_escape_markup_characters() {
        let html = highlight_html("a < b & <script>", false);
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn highlight_html_should_parse_math_when_asked() {
        let math = highlight_html("x^2 + sum_i", true);
        let markup = highlight_html("x^2 + sum_i", false);
        assert!(math.contains("typ-math-op"), "{math}");
        assert_ne!(math, markup);
    }

    #[test]
    fn highlight_html_should_keep_every_character_of_the_source() {
        let source = "= Title\n#let x = 1 // note\n*bold* $y$";
        let html = highlight_html(source, false);
        let text: String = {
            let mut out = String::new();
            let mut tag = false;
            for c in html.chars() {
                match c {
                    '<' => tag = true,
                    '>' => tag = false,
                    _ if !tag => out.push(c),
                    _ => {}
                }
            }
            out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
        };
        assert_eq!(text, source);
    }
}
