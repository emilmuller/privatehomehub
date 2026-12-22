use std::borrow::Cow;

pub const DAV: &str = "DAV:";
pub const CALDAV: &str = "urn:ietf:params:xml:ns:caldav";
/// Extensions that every calendar program knows.
pub const CALENDAR_SERVER: &str = "http://calendarserver.org/ns/";
pub const APPLE: &str = "http://apple.com/ns/ical/";

/// A few programs only understand these short forms, whatever the standard says.
const PREFIXES: &[(&str, &str)] = &[("d", DAV), ("c", CALDAV), ("cs", CALENDAR_SERVER), ("ic", APPLE)];

/// A namespace and a name in it.
pub type Name = (Cow<'static, str>, Cow<'static, str>);

pub(crate) fn name_of(node: roxmltree::Node) -> Name {
    let tag = node.tag_name();
    (tag.namespace().unwrap_or_default().to_owned().into(), tag.name().to_owned().into())
}

impl From<roxmltree::Node<'_, '_>> for Element {
    /// Only what it is called.
    fn from(node: roxmltree::Node) -> Self {
        Self::named(name_of(node))
    }
}

/// A piece of XML to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: Name,
    attributes: Vec<(&'static str, String)>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    pub fn new(namespace: &'static str, name: &'static str) -> Self {
        Self::named((namespace.into(), name.into()))
    }

    pub fn named(name: Name) -> Self {
        Self { name, attributes: vec![], text: String::new(), children: vec![] }
    }

    pub fn href(address: &str) -> Self {
        Self::new(DAV, "href").text(address)
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn attribute(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.attributes.push((name, value.into()));
        self
    }

    pub fn with(mut self, child: Self) -> Self {
        self.children.push(child);
        self
    }

    pub fn with_all(mut self, children: impl IntoIterator<Item = Self>) -> Self {
        self.children.extend(children);
        self
    }

    pub(crate) fn document(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self.write(&mut out, true);
        out
    }

    fn write(&self, out: &mut String, is_root: bool) {
        let (namespace, local) = &self.name;
        let prefix = PREFIXES.iter().find(|(_, known)| known == namespace).map(|(prefix, _)| *prefix);
        let tag = match prefix {
            Some(prefix) => format!("{prefix}:{local}"),
            // The ones without a prefix have none, so this never changes what is around it.
            None => local.to_string(),
        };
        out.push('<');
        out.push_str(&tag);
        if is_root {
            for (prefix, namespace) in PREFIXES {
                out.push_str(&format!(" xmlns:{prefix}=\"{namespace}\""));
            }
        }
        if prefix.is_none() {
            out.push_str(" xmlns=\"");
            escape(namespace, out);
            out.push('"');
        }
        for (name, value) in &self.attributes {
            out.push_str(&format!(" {name}=\""));
            escape(value, out);
            out.push('"');
        }
        if self.text.is_empty() && self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        escape(&self.text, out);
        for child in &self.children {
            child.write(out, false);
        }
        out.push_str(&format!("</{tag}>"));
    }
}

fn escape(text: &str, out: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Otherwise readers turn it into a line feed.
            '\r' => out.push_str("&#13;"),
            '\n' | '\t' => out.push(letter),
            // XML has no way to say these at all.
            letter if letter.is_control() || matches!(letter, '\u{fffe}' | '\u{ffff}') => {}
            letter => out.push(letter),
        }
    }
}
