//! Finds the earlier mails that a page repeats, so that whoever shows it can leave them out until somebody wants to see them.

use htmd::{
    HtmlToMarkdown,
    node::{Node, NodeType},
};

use crate::text::{introduces, is_only_the_beginning, repeats};

/// What [`mark`] puts on the parts of a page that only repeat something. Whoever draws it knows the same name.
pub const MARK: &str = " data-earlier=\"\"";

/// A step on the way through a page.
#[derive(Clone)]
pub struct Step<'t> {
    pub node: Node<'t>,
    /// For the beginning of something, the step where it ends. What ends is its own end.
    pub end: usize,
    pub is_end: bool,
}

/// What is in a page, in the order in which somebody reads it. Pages can be deeper than any stack.
pub fn steps(root: Node<'_>) -> Vec<Step<'_>> {
    let mut steps: Vec<Step<'_>> = vec![];
    let mut open = vec![];
    let mut next = Some(root);
    loop {
        while let Some(node) = next {
            open.push(steps.len());
            next = node.first_child();
            steps.push(Step { node, end: 0, is_end: false });
        }
        let Some(begin) = open.pop() else { return steps };
        let node = steps[begin].node.clone();
        steps[begin].end = steps.len();
        // What is beside the page is not in it.
        next = node.next_sibling().filter(|_| !open.is_empty());
        steps.push(Step { node, end: steps.len(), is_end: true });
    }
}

/// Whether something new begins on a line of its own there.
fn breaks_the_line(node: &Node<'_>) -> bool {
    let inline = [
        "a", "abbr", "b", "big", "code", "em", "font", "i", "img", "ins", "label", "s", "small", "span", "strike",
        "strong", "sub", "sup", "u", "wbr",
    ];
    node.tag_name().is_some_and(|name| !inline.contains(&name))
}

fn words<'n>(step: &'n Step<'_>) -> Option<String> {
    let text = step.node.text().filter(|_| !step.is_end)?;
    let text = text.replace(['\u{a0}', '\u{200b}', '\u{feff}'], " ");
    (!text.trim().is_empty()).then_some(text)
}

/// From where to where a page repeats what somebody wrote before. `None` if nobody can tell.
pub fn repeated(steps: &[Step<'_>]) -> Option<(usize, usize)> {
    let opens = |step: &Step<'_>| !step.is_end && step.node.node_type() == NodeType::Element;
    let marks = steps.iter().enumerate().filter(|(_, step)| opens(step) && repeats(&step.node));
    let (mut begin, mut end) = (None, None);
    for (at, step) in marks {
        begin = begin.or(Some(at));
        // Without one that holds everything, all that follows belongs to it.
        end = end.max((!is_only_the_beginning(&step.node)).then_some(step.end));
    }
    let last = steps.len() - 1;
    let (begin, end) = match begin {
        Some(begin) => (begin, end.unwrap_or(last)),
        None => (at_the_end(steps)?, last),
    };
    // Nor does anybody want to see the empty lines above it, and who wrote it when.
    let is_seen = |step: &Step<'_>| words(step).is_some() || opens(step) && step.node.tag_name() == Some("img");
    let seen = steps[..begin].iter().rposition(is_seen)?;
    let line = steps[..=seen].iter().rposition(|step| breaks_the_line(&step.node)).map_or(0, |at| at + 1);
    let says: String = steps[line..=seen].iter().filter_map(words).collect();
    if !introduces(says.trim()) {
        return Some((steps[seen].end + 1, end));
    }
    let seen = steps[..line].iter().rposition(is_seen)?;
    Some((steps[seen].end + 1, end))
}

/// Where the part begins that only quotes, in what no program has marked.
fn at_the_end(steps: &[Step<'_>]) -> Option<usize> {
    if let Some(at) =
        steps.iter().position(|step| words(step).is_some_and(|text| text.contains("-----Original Message-----")))
    {
        return Some(at);
    }
    let last = steps.iter().rposition(|step| words(step).is_some())?;
    // The outermost one that holds the last words.
    steps[..last].iter().position(|step| !step.is_end && step.end > last && step.node.tag_name() == Some("blockquote"))
}

/// The page with a mark on everything that it repeats. `None` if it repeats nothing, or nothing else.
pub fn mark(html: &str) -> Option<String> {
    let tree = HtmlToMarkdown::new().html_to_tree(html).ok()?;
    let steps = steps(tree.root());
    let (from, to) = repeated(&steps)?;
    let mut marked = String::with_capacity(html.len() + 64);
    let mut at = 0;
    while let Some(step) = steps.get(at) {
        at += 1;
        if step.is_end {
            marked.push_str(&step.node.closing_tag().unwrap_or_default());
            continue;
        }
        let (begin, whole) = (at - 1, step.node.html());
        let holds = |edge: usize| begin < edge && edge <= step.end;
        if begin >= from && step.end <= to {
            match step.node.tag_name() {
                Some(name) => {
                    let name = 1 + name.len();
                    marked.extend([&whole[..name], MARK, &whole[name..]]);
                }
                None if whole.trim().is_empty() => marked.push_str(&whole),
                None => marked.extend(["<span", MARK, ">", &whole, "</span>"]),
            }
        } else if holds(from) || holds(to) {
            // Only a part of it is repeated.
            marked.push_str(&step.node.opening_tag().unwrap_or_default());
            continue;
        } else {
            marked.push_str(&whole);
        }
        at = step.end + 1;
    }
    Some(marked)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What somebody sees of it, as the page of a mail gets to it.
    fn seen(html: &str) -> String {
        let marked = mark(html).unwrap_or_else(|| html.to_owned());
        let tree = HtmlToMarkdown::new().html_to_tree(&marked).unwrap();
        let steps = steps(tree.root());
        let mut seen = vec![];
        let mut at = 0;
        while let Some(step) = steps.get(at) {
            at += 1;
            if !step.is_end && step.node.attr("data-earlier").is_some() {
                at = step.end + 1;
            } else if let Some(text) = words(step) {
                seen.push(text.trim().to_owned());
            }
        }
        seen.join("|")
    }

    #[test]
    fn what_each_program_repeats_is_marked() {
        let gmail = "<body bgcolor=white><div dir=ltr>Yes, <b>gladly</b>!<br>Kim</div><br><div class=\"gmail_quote\"><div \
            class=gmail_attr>On Mon, 4 Jan 2027, Bo wrote:<br></div><blockquote class=\"gmail_quote\">Will you come?\
            </blockquote></div></body>";
        assert_eq!(seen(gmail), "Yes,|gladly|!|Kim");
        assert!(mark(gmail).unwrap().contains("<body bgcolor=\"white\">"));
        let outlook = "<style>p > b { color: red }</style><div class=WordSection1><p>Noon is fine.</p><p>&nbsp;</p><div><div \
            style='border:none;border-top:solid #E1E1E1 1.0pt'><p><b>From:</b> Bo</p></div></div><p>Is noon fine?</p></div>";
        assert_eq!(seen(outlook), "p > b { color: red }|Noon is fine.");
        assert!(mark(outlook).unwrap().contains("<style>p > b { color: red }</style>"));
        let web = "<div>Fine.</div><hr><div id=divRplyFwdMsg>From: Bo</div><div>Is noon fine?</div>";
        assert_eq!(seen(web), "Fine.");
        let thunderbird = "<p>Fine.</p><div class=moz-cite-prefix>On 4/1/27 Bo wrote:</div><blockquote type=cite>Is it?\
            </blockquote><p>Kim</p>";
        assert_eq!(seen(thunderbird), "Fine.|Kim");
    }

    #[test]
    fn who_wrote_it_goes_with_a_quote_that_nothing_marks() {
        let html = "<div>Yes!</div><div>On 4 Jan 2027, <a href='mailto:bo@x.example'>Bo</a> wrote:</div><br>
            <blockquote><p>Will you come?</p></blockquote>";
        assert_eq!(seen(html), "Yes!");
        assert_eq!(seen("Yes!<br><br>-----Original Message-----<br>From: Bo"), "Yes!");
    }

    #[test]
    fn a_page_that_repeats_nothing_stays_what_it_is() {
        for html in ["<p>Hello</p>", "", "<blockquote>All of it</blockquote>", "<div class=gmail_quote>Passed on</div>"]
        {
            assert!(mark(html).is_none(), "{html}");
        }
    }

    #[test]
    fn a_deep_page_is_no_problem() {
        let html = format!("<p>Yes</p>{}<div class=gmail_quote>No</div>", "<div>".repeat(20_000));
        assert_eq!(seen(&html), "Yes");
    }
}
