//! Formatting in what people write to others, such as bold words and lists.
//!
//! The text itself holds it, with the signs of Markdown, so it can be typed, and the assistant can write it too. For
//! everyone else there are buttons that type the signs ([`Format::apply`]), and while somebody writes, the words already
//! look like it ([`looks`]).
//!
//! Only what the buttons offer counts. Everything else stays what it is, because people write "# 1" or "C:\new" and mean
//! nothing by it. Lines end where somebody ended them.

mod signs;
mod write;

pub use signs::{Link, Look, Piece, link_at, looks};
pub use write::{Edit, Format, go_on, link};

use markdown::{CompileOptions, Constructs, Options, ParseOptions};

/// What people can do with a text.
fn rules() -> ParseOptions {
    let constructs = Constructs {
        attention: true,
        block_quote: true,
        // Only for what `ready` puts there.
        character_escape: true,
        gfm_autolink_literal: true,
        gfm_strikethrough: true,
        hard_break_trailing: true,
        label_start_link: true,
        label_end: true,
        list_item: true,
        ..nothing()
    };
    ParseOptions { constructs, gfm_strikethrough_single_tilde: false, ..ParseOptions::default() }
}

fn nothing() -> Constructs {
    Constructs {
        attention: false,
        autolink: false,
        block_quote: false,
        character_escape: false,
        character_reference: false,
        code_indented: false,
        code_fenced: false,
        code_text: false,
        definition: false,
        frontmatter: false,
        gfm_autolink_literal: false,
        gfm_footnote_definition: false,
        gfm_label_start_footnote: false,
        gfm_strikethrough: false,
        gfm_table: false,
        gfm_task_list_item: false,
        hard_break_escape: false,
        hard_break_trailing: false,
        heading_atx: false,
        heading_setext: false,
        html_flow: false,
        html_text: false,
        label_start_image: false,
        label_start_link: false,
        label_end: false,
        list_item: false,
        math_flow: false,
        math_text: false,
        mdx_esm: false,
        mdx_expression_flow: false,
        mdx_expression_text: false,
        mdx_jsx_flow: false,
        mdx_jsx_text: false,
        thematic_break: false,
    }
}

/// As a page for a browser or a mail. Nothing in it can do harm.
pub fn to_page(text: &str) -> String {
    let (ready, _) = signs::ready(text.trim());
    let options = Options { parse: rules(), compile: CompileOptions::default() };
    // Only what is not in these rules can fail.
    let page = markdown::to_html_with_options(&ready, &options).unwrap_or_default();
    ammonia::clean(&page).replace("<br>\n", "<br>").trim().to_owned()
}

/// For where nothing can be bold: without the signs, and with the addresses of its links.
pub fn to_plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut at = 0;
    for piece in looks(text) {
        plain += &text[at..piece.range.start];
        at = piece.range.end;
        let words = &text[piece.range];
        if !piece.look.sign || piece.look.block {
            plain += words;
        } else if let Some(address) = words.strip_prefix("](").and_then(|rest| rest.strip_suffix(')')) {
            plain += &format!(" <{address}>");
        }
    }
    plain + &text[at..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_write_becomes_a_page() {
        assert_eq!(
            to_page("Hi **Kim** & co\n\nSee https://a.example/x?a=1&b=2.\nBye"),
            "<p>Hi <strong>Kim</strong> &amp; co</p>\n<p>See <a href=\"https://a.example/x?a=1&amp;b=2\" \
             rel=\"noopener noreferrer\">https://a.example/x?a=1&amp;b=2</a>.<br>Bye</p>"
        );
        assert_eq!(
            to_page("We need:\n- _milk_\n- ~~eggs~~ bread\nThanks!"),
            "<p>We need:</p>\n<ul>\n<li><em>milk</em></li>\n<li><del>eggs</del> bread</li>\n</ul>\n<p>Thanks!</p>"
        );
        assert_eq!(to_page("> yours\nmine"), "<blockquote>\n<p>yours</p>\n</blockquote>\n<p>mine</p>");
        assert_eq!(
            to_page("Read [this](https://a.example)"),
            "<p>Read <a href=\"https://a.example\" rel=\"noopener noreferrer\">this</a></p>"
        );
    }

    #[test]
    fn what_nobody_means_as_formatting_stays() {
        for text in [
            "# 1 in the queue",
            "24. desember kommer mormor",
            "C:\\new\\*.txt and \\\\server\\x",
            "2 * 3 * 4",
            "snake_case_name",
            "a `b` ***",
            "---",
            "~5 kg",
            "&amp; is a sign",
        ] {
            let escaped = text.replace('&', "&amp;");
            assert_eq!(to_page(text), format!("<p>{escaped}</p>"));
        }
        assert_eq!(to_page("<Kim> <script>x</script>"), "<p>&lt;Kim&gt; &lt;script&gt;x&lt;/script&gt;</p>");
        assert_eq!(to_page("    far in"), "<p>far in</p>");
        // A link can't run anything.
        assert!(!to_page("[x](javascript:alert)").contains("javascript"));
    }

    #[test]
    fn a_plain_text_has_no_signs() {
        assert_eq!(
            to_plain("Hi **Kim**, read [this](https://a.example):\n- _a_\n- b"),
            "Hi Kim, read this <https://a.example>:\n- a\n- b"
        );
        assert_eq!(to_plain("2 * 3 \\* 4\n\n24. desember"), "2 * 3 \\* 4\n\n24. desember");
    }
}
