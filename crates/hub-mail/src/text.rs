//! Makes text to read out of what mail programs send.
//!
//! Most mails are pages for a browser, with tables that only say where things go, pictures that tell the sender when
//! they are looked at, and the whole conversation so far once more below. What people want to read is a small part of
//! that. It comes out as Markdown.

use htmd::{
    Element, HtmlToMarkdown,
    element_handler::{Context, HandlerResult, Handlers},
    node::Node,
    options::{BrStyle, BulletListMarker, HrStyle, Options},
};

/// Stand in the text where a page repeats earlier mails. Nobody writes these characters.
const BEGIN: char = '\u{e000}';
const END: char = '\u{e001}';

/// The text of a mail, before what it repeats was taken out.
#[derive(Debug, Default)]
pub struct Whole(String);

impl Whole {
    pub fn is_empty(&self) -> bool {
        self.0.chars().all(|c| c.is_whitespace() || [BEGIN, END].contains(&c))
    }

    /// What this mail says, and what it repeats below that.
    pub fn split(self) -> (String, String) {
        let tidy = |text: &str| tidy(&text.replace([BEGIN, END], ""));
        if let Some(begin) = self.0.find(BEGIN) {
            let after = self.0.rfind(END).filter(|end| *end > begin);
            let rest = after.map_or("", |end| self.0[end + END.len_utf8()..].trim());
            // Somebody who answers between the lines needs the lines. A name below is no answer.
            if rest.chars().count() < 200 {
                let own = tidy(&format!("{}\n\n{rest}", without_introduction(&self.0[..begin])));
                return (own, tidy(&self.0[begin..self.0.len() - rest.len()]));
            }
            return (tidy(&self.0), String::new());
        }
        let text = tidy(&self.0);
        match quotes_at_the_end(&text) {
            Some(at) => (without_introduction(&text[..at]).trim().to_owned(), text[at..].trim().to_owned()),
            None => (text, String::new()),
        }
    }
}

/// Whether a line is one like "On Monday, 4 January, Kim wrote:", in whatever language.
pub fn introduces(line: &str) -> bool {
    line.ends_with(':') && line.chars().count() < 250 && line.chars().any(|c| c.is_ascii_digit())
}

/// Without a last line that says who wrote what follows.
pub fn without_introduction(text: &str) -> &str {
    let text = text.trim_end();
    let line = text.rfind('\n').map_or(0, |at| at + 1);
    let last = text[line..].trim();
    if introduces(last) {
        return text[..line].trim_end();
    }
    // The line can be broken in two, when the address in it is long.
    let before = text[..line].trim_end();
    let begin = before.rfind('\n').map_or(0, |at| at + 1);
    let both = format!("{} {last}", &before[begin..]);
    if last.ends_with(':') && last.contains('@') && introduces(&both) { before[..begin].trim_end() } else { text }
}

/// Where the lines begin that only repeat something, if nothing else follows.
pub fn quotes_at_the_end(text: &str) -> Option<usize> {
    const OLD_WAY: &str = "-----Original Message-----";
    if let Some(at) = text.find(OLD_WAY) {
        return Some(at);
    }
    let mut begin = None;
    let mut at = text.len();
    for line in text.lines().rev() {
        at = text[..at].trim_end_matches('\n').len() - line.len();
        match line.trim() {
            "" => {}
            quote if quote.starts_with('>') => begin = Some(at),
            _ => break,
        }
    }
    begin.filter(|at| *at > 0)
}

/// Without the invisible characters that newsletters are full of, and with one empty line at most.
fn tidy(text: &str) -> String {
    let mut tidy = String::with_capacity(text.len());
    let mut empty = 0;
    let text =
        text.replace(['\0', '\r', '\u{200b}', '\u{feff}', '\u{34f}', '\u{ad}', '\u{2007}'], "").replace('\u{a0}', " ");
    for line in text.lines() {
        // These hold letters apart in some languages, but not where there are none.
        let is_filler =
            line.chars().all(|c| c.is_whitespace() || ['\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}'].contains(&c));
        if is_filler {
            empty += 1;
            continue;
        }
        if !tidy.is_empty() {
            tidy.push_str(if empty > 0 { "\n\n" } else { "\n" });
        }
        empty = 0;
        tidy.push_str(line.trim_end_matches(['\t', '\u{200c}']));
    }
    tidy.trim().to_owned()
}

/// From the text that programs send along for those who do not show pages.
pub fn from_plain(text: &str, is_flowed: bool) -> Whole {
    let text = text.replace("\r\n", "\n");
    let mut lines: Vec<String> = vec![];
    let mut goes_on = false;
    for line in text.lines() {
        // A space in front keeps servers from taking the line for something else.
        let line = if is_flowed { line.strip_prefix(' ').unwrap_or(line) } else { line };
        let continues = is_flowed && line.ends_with(' ') && line != "-- ";
        match lines.last_mut().filter(|_| goes_on && !line.starts_with('>')) {
            Some(last) => last.push_str(line),
            None => lines.push(line.to_owned()),
        }
        goes_on = continues;
    }
    if !is_flowed {
        lines = unwrapped(lines);
    }
    let mut out = String::with_capacity(text.len());
    for (index, line) in lines.iter().enumerate() {
        let is_followed = lines.get(index + 1).is_some_and(|next| !next.trim().is_empty());
        out.push_str(&escaped(line.trim_end()));
        // Two spaces keep the line where it ends.
        out.push_str(if is_followed && !line.trim().is_empty() && !line.starts_with('>') { "  \n" } else { "\n" });
    }
    Whole(out)
}

/// Many programs break the lines of plain text after 70 to 78 letters. In a column of another width that leaves long and
/// short lines in turn, which are hard to read. So these lines go together again, and the breaks that somebody made stay.
///
/// The two are easy to tell apart: a program only goes to the next line when the next word has no room in this one.
fn unwrapped(lines: Vec<String>) -> Vec<String> {
    let length = |line: &str| line.trim_end().chars().count();
    let is_address = |word: &str| word.contains("://");
    let is_text = |line: &str| {
        let is_table = line.trim().contains("   ") || line.contains(['\t', '|']);
        !line.starts_with('>') && !is_table && line.chars().any(char::is_alphabetic)
    };
    let is_item = |line: &str| {
        let first = line.split_whitespace().next().unwrap_or_default();
        let number = first.trim_end_matches(['.', ')']);
        ["-", "*", "•", "+"].contains(&first)
            || number.len() < first.len() && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
    };
    let written = lines.iter().take_while(|line| line.trim_end() != "--").count();
    // An address is never broken, so it says nothing about how long lines get.
    let whole = lines[..written].iter().filter(|line| !line.starts_with('>') && !line.split(' ').any(is_address));
    let column = whole.map(|line| length(line)).max().unwrap_or_default();
    let goes_on = |line: &str, next: &str| {
        let word = next.split_whitespace().next().map_or(0, |word| word.chars().count());
        is_text(line) && is_text(next) && !is_item(next) && word > 0 && length(line) + 1 + word > column
    };
    let starts_small = |line: &str| line.trim_start().starts_with(char::is_lowercase);
    let is_wrapped = (60..=80).contains(&column)
        && lines[..written].windows(2).any(|two| starts_small(&two[1]) && goes_on(&two[0], &two[1]));
    if !is_wrapped {
        return lines;
    }
    let mut whole: Vec<String> = Vec::with_capacity(lines.len());
    let mut before = String::new();
    for (index, line) in lines.into_iter().enumerate() {
        match whole.last_mut().filter(|_| index < written && goes_on(&before, &line)) {
            Some(last) => {
                last.truncate(last.trim_end().len());
                last.push(' ');
                last.push_str(line.trim_start());
            }
            None => whole.push(line.clone()),
        }
        before = line;
    }
    whole
}

/// So that nothing in a line of plain text turns into something else. Lists and quotes may stay what they are.
fn escaped(line: &str) -> String {
    let start = line.trim_start();
    // Four spaces would make it a program.
    let (front, rest) = match start.chars().next() {
        Some('>') => {
            let marks = start.find(|c| c != '>' && c != ' ').unwrap_or(start.len());
            start.split_at(marks)
        }
        Some('-' | '*' | '•') if start.chars().nth(1) == Some(' ') => {
            ("- ", start[start.chars().next().map_or(0, char::len_utf8)..].trim_start())
        }
        _ => ("", start),
    };
    let mut out = front.to_owned();
    for (index, word) in rest.split(' ').enumerate() {
        if index > 0 {
            out.push(' ');
        }
        if let Some(at) = word.find("https://").or_else(|| word.find("http://")) {
            let end = word[at..].find(['<', '>', '"', ')', ']']).map_or(word.len(), |end| at + end);
            let end = at + word[at..end].trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
            out.push_str(&plain_words(word[..at].trim_end_matches('<')));
            out.push_str(&format!("<{}>", &word[at..end]));
            out.push_str(&plain_words(word[end..].trim_start_matches('>')));
        } else {
            out.push_str(&plain_words(word));
        }
    }
    out
}

fn plain_words(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for (index, c) in word.char_indices() {
        let is_special = matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '$' | '~' | '|')
            // A line of these makes the one above a heading.
            || index == 0 && matches!(c, '#' | '=' | '+' | '-') && word.len() > 1;
        if is_special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn attribute(node: &Node<'_>, name: &str) -> String {
    node.attr(name).map(|value| value.to_string()).unwrap_or_default()
}

/// Most newsletters begin with a line that only shows in lists.
fn is_hidden(element: &Element) -> bool {
    is_hidden_by(&attribute(element.node, "style")) || element.node.attr("hidden").is_some()
}

pub fn is_hidden_by(style: &str) -> bool {
    let style: String = style.to_lowercase().split_whitespace().collect();
    let hides = ["display:none", "visibility:hidden", "max-height:0", "font-size:0", "mso-hide:all"];
    // `font-size:0.9em` is small and not gone.
    let is_zero = |rule: &str| {
        style
            .find(rule)
            .is_some_and(|at| !style[at + rule.len()..].starts_with(['.', '1', '2', '3', '4', '5', '6', '7', '8', '9']))
    };
    hides.iter().any(|rule| is_zero(rule))
}

/// Where programs put the mails that they repeat.
pub fn repeats(node: &Node<'_>) -> bool {
    let (class, id) = (attribute(node, "class"), attribute(node, "id"));
    let has = |names: &[&str]| class.split(' ').any(|class| names.contains(&class));
    has(&[
        "gmail_quote",
        "gmail_quote_container",
        "yahoo_quoted",
        "moz-cite-prefix",
        "protonmail_quote",
        "tutanota_quote",
    ]) || ["divRplyFwdMsg", "appendonsend", "isReplyContent", "OLK_SRC_BODY_SECTION"].contains(&id.as_str())
        || id.starts_with("mail-editor-reference-message")
        || node.tag_name() == Some("blockquote") && attribute(node, "type").eq_ignore_ascii_case("cite")
        || is_line_of_outlook(node)
}

/// Outlook only draws a line above the names of who wrote what is below.
fn is_line_of_outlook(node: &Node<'_>) -> bool {
    let style: String = attribute(node, "style").to_lowercase().split_whitespace().collect();
    node.tag_name() == Some("div")
        && ["border-top:solid#e1e1e1", "border-top:solid#b5c4df"].iter().any(|line| style.contains(line))
}

/// Everything after these belongs to what is repeated, not only what is in them.
pub fn is_only_the_beginning(node: &Node<'_>) -> bool {
    let (class, id) = (attribute(node, "class"), attribute(node, "id"));
    is_line_of_outlook(node)
        || class.contains("moz-cite-prefix")
        || ["divRplyFwdMsg", "appendonsend"].contains(&id.as_str())
}

fn inside(handlers: &dyn Handlers, element: &Element) -> String {
    handlers.walk_children_content(element.node, element.context)
}

fn block(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    if is_hidden(element) {
        return Some("".into());
    }
    let content = inside(handlers, element);
    let content = content.trim_matches('\n');
    if repeats(element.node) {
        // The end is found by the last one of these. Without one, everything below is repeated.
        let end = if is_only_the_beginning(element.node) { String::new() } else { END.to_string() };
        return Some(format!("\n\n{BEGIN}{content}{end}\n\n").into());
    }
    Some(if content.trim().is_empty() { "".into() } else { format!("\n\n{content}\n\n").into() })
}

/// What is in the cells of a row, without the empty ones that only make room.
fn cells(handlers: &dyn Handlers, row: &Node, context: Context) -> Vec<String> {
    let mut cells = vec![];
    for child in row.children().iter().filter(|child| matches!(child.tag_name(), Some("td" | "th"))) {
        let cell = handlers.handle(&child, context).map(|cell| cell.content).unwrap_or_default();
        if !cell.trim().is_empty() {
            cells.push(cell.trim().to_owned());
        }
    }
    cells
}

/// Whether the cells of a row say something together, such as in a line of a receipt.
fn is_line(cells: &[String]) -> bool {
    let is_short =
        |cell: &String| !cell.contains(['\n', BEGIN, END]) && !cell.starts_with(['#', '>']) && !cell.starts_with("- ");
    cells.len() > 1 && cells.iter().all(is_short) && cells.iter().map(|cell| cell.chars().count()).sum::<usize>() < 160
}

/// A row that says something by itself stays one line.
fn row(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    if is_hidden(element) {
        return Some("".into());
    }
    let cells = cells(handlers, element.node, element.context);
    let content = cells.join(if is_line(&cells) { " · " } else { "\n\n" });
    Some(if content.is_empty() { "".into() } else { format!("\n\n{content}\n\n").into() })
}

/// Most tables in mails only hold a design in place, so what is in them stands one below the other. Those that really are
/// tables stay together.
fn table(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let is_section = |node: &Node| matches!(node.tag_name(), Some("thead" | "tbody" | "tfoot"));
    let is_row = |node: &Node| node.tag_name() == Some("tr");
    let is_table = |node: &Node| node.tag_name() == Some("table");
    let holds_another = element.node.children().iter().any(|child| child.find(is_table).is_some());
    if is_hidden(element) || repeats(element.node) || holds_another {
        return block(handlers, element);
    }
    let mut rows = vec![];
    let mut has_head = false;
    for child in element.node.children().iter() {
        let children = child.children();
        let inside: Vec<Node> = if is_section(&child) { children.iter().collect() } else { vec![child] };
        for row in inside.iter().filter(|node| is_row(node)) {
            let is_head = row.children().iter().any(|cell| cell.tag_name() == Some("th"))
                && !row.children().iter().any(|cell| cell.tag_name() == Some("td"));
            has_head |= rows.is_empty() && is_head;
            rows.push(cells(handlers, row, element.context));
        }
    }
    rows.retain(|row| !row.is_empty());
    if rows.len() < 2 || !rows.iter().all(|row| is_line(row)) {
        return block(handlers, element);
    }
    let columns = rows[0].len();
    if !has_head || rows.iter().any(|row| row.len() != columns) {
        let lines: Vec<String> = rows.iter().map(|row| row.join(" · ")).collect();
        return Some(format!("\n\n{}\n\n", lines.join("  \n")).into());
    }
    let lines = rows.iter().map(|row| {
        let cells: Vec<String> = row.iter().map(|cell| cell.replace('|', "\\|")).collect();
        format!("| {} |", cells.join(" | "))
    });
    let mut lines: Vec<String> = lines.collect();
    lines.insert(1, format!("|{}", " --- |".repeat(columns)));
    Some(format!("\n\n{}\n\n", lines.join("\n")).into())
}

/// What a link says. Many newsletters have only a picture in it.
fn link(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let content = inside(handlers, element);
    let words = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let address = attribute(element.node, "href").trim().replace([' ', '\n', '\t'], "");
    let is_page = ["https://", "http://", "mailto:", "tel:"].iter().any(|kind| address.starts_with(kind));
    if words.is_empty() {
        let picture = element.node.find(|node| node.tag_name() == Some("img") && node.attr("alt").is_some());
        let says = picture.and_then(|picture| picture.attr("alt").map(|alt| plain_words(alt.trim())));
        let says = says.filter(|says| is_page && says.chars().count() > 2);
        return Some(says.map_or_else(|| "".into(), |says| format!("[{says}](<{address}>)").into()));
    }
    if !is_page || address.contains(['<', '>']) {
        return Some(content.into());
    }
    // A heading or several paragraphs cannot be in a link.
    if content.trim().contains("\n\n") || words.starts_with('#') || words.contains("](") {
        return Some(format!("{content}\n\n[{}](<{address}>)\n\n", plain_words(host(&address))).into());
    }
    Some(format!("[{words}](<{address}>)").into())
}

fn host(address: &str) -> &str {
    address.split("://").last().and_then(|rest| rest.split(['/', '?']).next()).unwrap_or(address)
}

/// From a page.
pub fn from_page(html: &str) -> Whole {
    let options = Options {
        br_style: BrStyle::TwoSpaces,
        bullet_list_marker: BulletListMarker::Dash,
        hr_style: HrStyle::Dashes,
        ul_bullet_spacing: 1,
        ol_number_spacing: 1,
        ..Options::default()
    };
    let blocks =
        vec!["div", "tbody", "thead", "tfoot", "td", "th", "section", "article", "header", "footer", "main", "center"];
    let quote = |handlers: &dyn Handlers, element: &Element| match repeats(element.node) {
        true => block(handlers, element),
        false => handlers.fallback(element),
    };
    let unless_hidden = |handlers: &dyn Handlers, element: &Element| match is_hidden(element) {
        true => Some("".into()),
        false => handlers.fallback(element),
    };
    let converter = HtmlToMarkdown::builder()
        .options(options)
        .skip_tags(vec![
            "head", "title", "style", "script", "noscript", "template", "svg", "form", "iframe", "object", "video",
            "audio",
        ])
        .add_handler(blocks, block)
        .add_handler(vec!["table"], table)
        .add_handler(vec!["tr"], row)
        .add_handler(vec!["a"], link)
        .add_handler(vec!["blockquote"], quote)
        .add_handler(vec!["span", "p"], unless_hidden)
        .add_handler(vec!["img"], |_: &dyn Handlers, _: &Element| Some("".into()))
        .build();
    let html = html.replace([BEGIN, END], "");
    // A page that cannot be read is no reason to lose the mail. The plain text is taken then.
    let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| converter.convert(html.as_str())));
    Whole(text.ok().and_then(Result::ok).unwrap_or_default())
}

/// What somebody can read of a text: without marks, without the addresses behind links, and without a signature.
pub fn only_words(text: &str) -> String {
    use markdown::mdast::Node;
    fn read(node: &Node, words: &mut String) {
        match node {
            Node::Text(text) => words.push_str(&text.value),
            Node::InlineCode(code) => words.push_str(&code.value),
            Node::Code(code) => words.push_str(&code.value),
            Node::Html(html) => words.push_str(&html.value),
            Node::Image(image) => words.push_str(&image.alt),
            Node::Break(_) => words.push('\n'),
            _ => node.children().into_iter().flatten().for_each(|child| read(child, words)),
        }
        let ends = match node {
            Node::Paragraph(_) | Node::Heading(_) | Node::Code(_) | Node::TableRow(_) => "\n",
            Node::TableCell(_) => " ",
            _ => "",
        };
        words.push_str(ends);
    }
    let mut words = String::with_capacity(text.len());
    match markdown::to_mdast(text, &markdown::ParseOptions::gfm()) {
        Ok(all) => read(&all, &mut words),
        // Only pages with code in them can fail.
        Err(_) => words.push_str(text),
    }
    let own: Vec<&str> = words.lines().map(str::trim_end).take_while(|line| *line != "--").collect();
    own.join("\n").trim().to_owned()
}

/// The beginning of a text on one line, without any marks.
pub fn beginning(text: &str, longest: usize) -> String {
    let mut line = String::new();
    let mut chars = text.chars().peekable();
    let mut is_in_address = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => line.extend(chars.next()),
            '(' if line.ends_with(']') => {
                line.pop();
                is_in_address = true;
            }
            ')' if is_in_address => is_in_address = false,
            _ if is_in_address => {}
            '[' | '*' | '#' | '`' | '>' => {}
            _ if c.is_whitespace() => {
                if !line.ends_with(' ') && !line.is_empty() {
                    line.push(' ');
                }
            }
            _ => line.push(c),
        }
        if line.chars().count() > longest {
            line.push('…');
            break;
        }
    }
    line.replace(']', "").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_mails_are_taken_out() {
        let html = "<div dir=ltr>Yes, <b>gladly</b>!<br>Kim</div><br><div class=\"gmail_quote\"><div class=gmail_attr>On \
            Mon, 4 Jan 2027, Bo wrote:<br></div><blockquote class=\"gmail_quote\">Will you come?</blockquote></div>";
        let (own, quoted) = from_page(html).split();
        assert_eq!(own, "Yes, **gladly**!  \nKim");
        assert!(quoted.contains("Will you come?") && quoted.contains("Bo wrote"), "{quoted}");

        let plain =
            "Yes!\n\nKim\n\nDen man. 4. jan. 2027 kl. 09:12 skrev Bo\n<bo@example.com>:\n\n> Will you come?\n> Bo\n";
        let (own, quoted) = from_plain(plain, false).split();
        assert_eq!((own.as_str(), quoted.as_str()), ("Yes!\n\nKim", "> Will you come?\n> Bo"));
    }

    #[test]
    fn answers_between_the_lines_stay() {
        let plain = "> Will you come?\nYes!\n> Bring a cake?\nOf course.";
        assert_eq!(from_plain(plain, false).split().1, "");
    }

    #[test]
    fn a_search_reads_only_words() {
        let text = "Hi **Bo**,\n\nsee [the plan](<https://a.example/x?id=1>).\n\n- one\n- two\n\n| Due | 4 May |\n|---|---|\n| Pay | 5 kr |\n\n--  \nKim\nBig Company";
        assert_eq!(only_words(text), "Hi Bo,\nsee the plan.\none\ntwo\nDue 4 May\nPay 5 kr");
        assert_eq!(only_words("Yes  \n\\-- no"), "Yes\n-- no");
    }

    #[test]
    fn outlook_only_draws_a_line() {
        let html = "<p>Fine with me.</p><div style='border:none;border-top:solid #E1E1E1 1.0pt'><p><b>From:</b> Bo</p></div><p>Is noon fine?</p>";
        let (own, quoted) = from_page(html).split();
        assert_eq!(own, "Fine with me.");
        assert!(quoted.contains("Is noon fine?"), "{quoted}");
    }

    #[test]
    fn newsletters_become_readable() {
        let html = "<style>p{}</style><div style='display:none; max-height:0px'>Peek &#847; &zwnj;</div><table><tr><td><h1>Sale</h1>\
            </td></tr><tr><td>Shoes</td><td>2</td><td>$ 59</td></tr><tr><td><a href='https://shop.example/x'><img alt='Our shop' src=x></a>\
            <img src='https://spy.example/1.gif' width=1></td></tr></table><p style='font-size:0.9em'>Bye</p>";
        let (own, _) = from_page(html).split();
        assert_eq!(own, "# Sale\n\nShoes · 2 · \\$ 59\n\n[Our shop](<https://shop.example/x>)\n\nBye");
        assert_eq!(beginning(&own, 40), "Sale Shoes · 2 · $ 59 Our shop Bye");
    }

    #[test]
    fn tables_stay_together() {
        let rows = "<tr><td>Milk</td><td><b>20 kr</b></td></tr><tr><td>Bread</td><td>35 | 40</td></tr>";
        let (bill, _) = from_page(&format!("<table><tbody>{rows}</tbody></table>")).split();
        assert_eq!(bill, "Milk · **20 kr**  \nBread · 35 | 40");
        let head = "<thead><tr><th>What</th><th>Price</th></tr></thead>";
        let (bill, _) = from_page(&format!("<table>{head}<tbody>{rows}</tbody></table>")).split();
        assert_eq!(bill, "| What | Price |\n| --- | --- |\n| Milk | **20 kr** |\n| Bread | 35 \\| 40 |");
    }

    #[test]
    fn lines_that_a_program_broke_go_together() {
        let plain = "Hi Bo,\nthanks for the invitation. We would love to come on Saturday, but the\nkids have football \
                     until three. Would four o'clock be fine as well? We\ncan bring a cake.\n\nThings to bring:\n- the \
                     large blanket, which is still in the car since the last time we\n  were at the lake\n- two chairs\n\n\
                     Kim\nMain Street 5\n-- \nKim Holm, who has a very long line about the company in every email here\n\
                     and more";
        let (own, _) = from_plain(plain, false).split();
        let lines: Vec<&str> = own.lines().map(str::trim_end).collect();
        assert_eq!(lines[0], "Hi Bo,");
        assert_eq!(
            lines[1],
            "thanks for the invitation. We would love to come on Saturday, but the kids have football until three. \
             Would four o'clock be fine as well? We can bring a cake."
        );
        assert_eq!(
            lines[3..7],
            [
                "Things to bring:",
                "- the large blanket, which is still in the car since the last time we were at the lake",
                "- two chairs",
                ""
            ]
        );
        assert_eq!(lines[7..9], ["Kim", "Main Street 5"]);
        assert_eq!(lines.last(), Some(&"and more"));
        // Nobody broke these but who wrote them.
        let poem = "Roses are red\nviolets are blue\nand this is a line that somebody wrote in one go, without any break at all";
        assert_eq!(from_plain(poem, false).split().0.lines().count(), 3);
    }

    #[test]
    fn plain_text_stays_what_it_is() {
        let (own, _) = from_plain("Costs *5* $ or 10_000\nSee https://a.example/b_c.\n- one\n- two", false).split();
        assert_eq!(own, "Costs \\*5\\* \\$ or 10\\_000  \nSee <https://a.example/b_c>.  \n- one  \n- two");
        assert_eq!(from_plain("one long \nline", true).split().0, "one long line");
    }
}
