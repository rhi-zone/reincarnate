//! The HTML that Harlowe makes of markup, and the elements a browser makes of it: the module
//! `renderer` of the story format, and jQuery's `parseHTML`.
//!
//! Text goes into the HTML as it is, so what a browser reads in it (character references,
//! a `<` that is not a tag to Harlowe, tags that are not nested) is read by an HTML parser.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::{Rc, Weak};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{expanded_name, local_name, ns, Attribute, ExpandedName, ParseOpts, QualName};

use super::ast::Span;
use super::macros::normalize_macro_name;
use super::markup::{Align, Column, Dialect, Kind, Token};

/// The content of a hook, before it is shown.
#[derive(Debug, Clone)]
pub enum HookSource {
    Tokens(Vec<Token>),
    /// Markup that is read again when it is shown.
    Markup(Span),
}

/// What a text shows: elements, text, and what is replaced when the text is run.
#[derive(Debug, Clone)]
pub enum Shown {
    Text(String),
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
        children: Vec<Shown>,
    },
    /// A variable, macro call or link.
    Expression(Token),
    Hook {
        /// As Harlowe writes the names of hooks: in lower case, without `-` and `_`.
        name: Option<String>,
        hidden: bool,
        source: HookSource,
    },
    /// Something that is not known to be shown in any one way.
    Unsupported(String),
}

/// What the tokens, which are of `source`, show.
pub fn show(source: &str, tokens: &[Token], dialect: Dialect) -> Vec<Shown> {
    let mut renderer = Renderer {
        source,
        dialect,
        expressions: Vec::new(),
        hooks: Vec::new(),
        unsupported: Vec::new(),
    };
    let html = renderer.render(tokens);
    let mut shown = parse_html(&html, dialect, &mut renderer);
    let unsupported = std::mem::take(&mut renderer.unsupported);
    shown.extend(unsupported.into_iter().map(Shown::Unsupported));
    shown
}

struct Renderer<'a> {
    source: &'a str,
    dialect: Dialect,
    /// What the `tw-expression` elements of the HTML stand for, by their `code` attribute.
    expressions: Vec<Option<Token>>,
    /// What the `tw-hook` elements of the HTML stand for, by their `source` attribute.
    hooks: Vec<Option<Shown>>,
    unsupported: Vec<String>,
}

impl Renderer<'_> {
    fn text(&self, span: Span) -> &str {
        &self.source[span.start..span.end]
    }

    fn hook(&mut self, html: &mut String, name: Option<&String>, hidden: bool, source: HookSource) {
        let _ = write!(html, "<tw-hook source=\"{}\"></tw-hook>", self.hooks.len());
        self.hooks.push(Some(Shown::Hook {
            name: name.map(|name| normalize_macro_name(name)),
            hidden,
            source,
        }));
    }

    fn pair(&mut self, html: &mut String, token: &Token, tag: &str) {
        let content = self.render(&token.children);
        if !content.is_empty() {
            let _ = write!(html, "<{tag}>{content}</{tag}>");
        }
    }

    /// The HTML of a list whose first item is `tokens[start]`, and the index of the last
    /// token in it.
    fn list(&mut self, html: &mut String, tokens: &[Token], start: usize) -> usize {
        let depth_in_list = |token: &Token| match (&tokens[start].kind, &token.kind) {
            (Kind::Bulleted(_), Kind::Bulleted(depth))
            | (Kind::Numbered(_), Kind::Numbered(depth)) => Some(*depth),
            _ => None,
        };
        let tag = match tokens[start].kind {
            Kind::Numbered(_) => "ol",
            _ => "ul",
        };
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        *html += &open;
        let mut depth = 1usize;
        let mut i = start;
        while let Some(token) = tokens.get(i) {
            if let Some(new_depth) = depth_in_list(token) {
                *html += &open.repeat(new_depth.saturating_sub(depth));
                *html += &close.repeat(depth.saturating_sub(new_depth));
                depth = new_depth;
                if self.dialect.is_3_0 {
                    self.pair(html, token, "li");
                } else {
                    *html += "<li>";
                }
            } else if self.dialect.is_3_0 {
                i -= 1;
                break;
            } else if token.kind == Kind::Br {
                *html += "</li>";
                if tokens.get(i + 1).and_then(depth_in_list).is_none() {
                    break;
                }
            } else {
                *html += &self.render(std::slice::from_ref(token));
            }
            i += 1;
        }
        *html += &close.repeat(depth + 1);
        i
    }

    /// The HTML of `=><=` alignments from `tokens[start]` on, and the index of the last
    /// token in them.
    fn alignments(&mut self, html: &mut String, tokens: &[Token], start: usize) -> usize {
        const CENTER: &str = "text-align: center; max-width:50%; ";
        let mut i = start;
        while let Some(Kind::Align(align)) = tokens.get(i).map(|token| &token.kind) {
            let style = match align {
                Align::Left => return i,
                Align::Center => format!("{CENTER}margin-left: auto; margin-right: auto;"),
                Align::Right => "text-align: right;".to_string(),
                Align::Justify => "text-align: justify;".to_string(),
                Align::Percent(0) => String::new(),
                Align::Percent(percent) => format!("{CENTER}margin-left: {percent}%;"),
            };
            let style = match style.as_str() {
                "" => String::new(),
                style => format!("style=\"{style}\""),
            };
            let end = section_end(tokens, i + 1, |kind| matches!(kind, Kind::Align(_)));
            let content = self.render(&tokens[i + 1..end]);
            let _ = writeln!(html, "<tw-align {style}>{content}</tw-align>");
            i = end;
        }
        i
    }

    /// The HTML of columns from `tokens[start]` on, and the index of the last token in them.
    fn columns(&mut self, html: &mut String, tokens: &[Token], start: usize) -> usize {
        let mut columns: Vec<(&'static str, Column, String)> = Vec::new();
        let mut i = start;
        while let Some(Kind::Column(column)) = tokens.get(i).map(|token| &token.kind) {
            let Some(side) = column.side else {
                break;
            };
            let end = section_end(tokens, i + 1, |kind| matches!(kind, Kind::Column(_)));
            columns.push((side, *column, self.render(&tokens[i + 1..end])));
            i = end;
        }
        if columns.is_empty() {
            return i;
        }
        let width: usize = columns.iter().map(|(_, column, _)| column.width).sum();
        *html += "<tw-columns>";
        for (side, column, content) in columns {
            let _ = writeln!(
                html,
                "<tw-column type={side}  style=\"width:{}%; margin-left: {}em; \
                 margin-right: {}em;\"{}>{content}</tw-column>",
                column.width as f64 / width as f64 * 100.0,
                column.margin_left,
                column.margin_right,
                if self.dialect.is_3_0 { " " } else { "" },
            );
        }
        *html += "</tw-columns>";
        i
    }

    fn render(&mut self, tokens: &[Token]) -> String {
        let mut html = String::new();
        // The open tags of tables, in lower case.
        let mut tables: Vec<String> = Vec::new();
        let mut i = 0;
        while let Some(token) = tokens.get(i) {
            match &token.kind {
                Kind::Error => self.unsupported.push(
                    "`<<`, for which Harlowe shows an error if it starts a macro of another \
                     story format"
                        .to_string(),
                ),
                Kind::Link { text, .. } if text.start == text.end => self
                    .unsupported
                    .push("a link without text, for which Harlowe shows an error".to_string()),
                Kind::MacroFront { name } => self
                    .unsupported
                    .push(format!("`({name}:` without the `)` that ends it")),
                Kind::Bulleted(_) | Kind::Numbered(_) => i = self.list(&mut html, tokens, i),
                // The loops in Harlowe that take a run of these end one token after it, and the
                // loop around them goes past that token.
                Kind::Align(_) => i = self.alignments(&mut html, tokens, i),
                Kind::Column(_) => i = self.columns(&mut html, tokens, i),
                Kind::Heading(depth) if self.dialect.is_3_0 => {
                    self.pair(&mut html, token, &format!("h{depth}"));
                }
                Kind::Heading(depth) => {
                    let _ = write!(html, "<h{depth}>");
                    i += 1;
                    while let Some(token) = tokens.get(i) {
                        if token.kind == Kind::Br {
                            let _ = write!(html, "</h{depth}>");
                            break;
                        }
                        html += &self.render(std::slice::from_ref(token));
                        i += 1;
                    }
                }
                Kind::Br => {
                    let is_shown = |tag: &String| tag.contains("td") || tag.contains("th");
                    if tables.last().is_none_or(is_shown) {
                        html += "<br>";
                        while let Some(next) = tokens.get(i + 1).filter(|_| !self.dialect.is_3_0) {
                            html += match next.kind {
                                Kind::Br => "<tw-consecutive-br></tw-consecutive-br>",
                                Kind::Tag if is_br_tag(self.text(next.span)) => {
                                    "<tw-consecutive-br data-raw></tw-consecutive-br>"
                                }
                                _ => break,
                            };
                            i += 1;
                        }
                    }
                }
                Kind::Hr => html += "<hr>",
                Kind::EscapedLine | Kind::Comment => {}
                Kind::Tag | Kind::ScriptStyleTag => self.tag(&mut html, &mut tables, token),
                Kind::Sup => self.pair(&mut html, token, "sup"),
                Kind::Strong => self.pair(&mut html, token, "strong"),
                Kind::Em => self.pair(&mut html, token, "em"),
                Kind::Strike => self.pair(&mut html, token, "s"),
                Kind::Bold => self.pair(&mut html, token, "b"),
                Kind::Italic => self.pair(&mut html, token, "i"),
                Kind::Collapsed => self.pair(&mut html, token, "tw-collapsed"),
                Kind::Hook { name, hidden } => {
                    let source = if self.dialect.rereads_hooks {
                        HookSource::Markup(token.inner)
                    } else {
                        HookSource::Tokens(token.children.clone())
                    };
                    self.hook(&mut html, name.as_ref(), *hidden, source);
                }
                Kind::UnclosedHook { name, hidden } => {
                    let source = if self.dialect.rereads_hooks {
                        let end = tokens.last().map_or(token.span.end, |last| last.span.end);
                        HookSource::Markup(Span::new(token.span.end, end))
                    } else {
                        HookSource::Tokens(tokens[i + 1..].to_vec())
                    };
                    self.hook(&mut html, name.as_ref(), *hidden, source);
                    return html;
                }
                Kind::UnclosedCollapsed => {
                    let content = self.render(&tokens[i + 1..]);
                    let _ = write!(html, "<tw-collapsed>{content}</tw-collapsed>");
                    return html;
                }
                Kind::Verbatim => {
                    let text = escape(self.text(token.inner)).replace('\n', "<br>");
                    let _ = write!(html, "<tw-verbatim>{text}</tw-verbatim>");
                }
                Kind::Link { .. } | Kind::Variable | Kind::TempVariable | Kind::Macro { .. } => {
                    let code = self.expressions.len();
                    let _ = write!(html, "<tw-expression code=\"{code}\"></tw-expression>");
                    self.expressions.push(Some(token.clone()));
                }
                _ if !token.children.is_empty() => html += &self.render(&token.children),
                _ => html += self.text(token.span),
            }
            i += 1;
        }
        html
    }

    fn tag(&mut self, html: &mut String, tables: &mut Vec<String>, token: &Token) {
        const TABLES: &[&str] = &["table", "thead", "tbody", "tr", "tfoot", "td", "th", "svg"];
        let text = self.text(token.span).to_string();
        let lower = text.to_lowercase();
        let is_end = lower.starts_with("</");
        let is_empty = !self.dialect.is_before_3_3_4 && lower.ends_with("/>");
        let name = &lower[1 + usize::from(is_end)..];
        // `\b` takes `-` for the end of a word.
        let word = name.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        if TABLES.contains(&&name[..word.unwrap_or(name.len())]) && !is_empty {
            if is_end {
                tables.pop();
            } else {
                tables.push(lower.clone());
            }
        }
        let end = name.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
        let name = &name[..end.unwrap_or(name.len())];
        // Harlowe looks for some of its own elements in what it draws.
        if name.starts_with("tw-") || name == "script" || name == "svg" || name == "math" {
            self.unsupported.push(format!("`<{name}>` markup"));
        }
        if is_end {
            *html += &text;
        } else if is_empty {
            let name = &text[1..1 + name.len()];
            let _ = write!(html, "{} data-raw></{name}>", &text[..text.len() - 2]);
        } else if let Some(text) = text.strip_suffix('>') {
            let _ = write!(html, "{text} data-raw>");
        }
    }
}

/// The index from `start` on of the next token that starts a section, or the end.
fn section_end(tokens: &[Token], start: usize, starts_section: fn(&Kind) -> bool) -> usize {
    let next = tokens[start..]
        .iter()
        .position(|token| starts_section(&token.kind));
    next.map_or(tokens.len(), |i| start + i)
}

fn is_br_tag(tag: &str) -> bool {
    let Some(rest) = tag.get(..3).filter(|s| s.eq_ignore_ascii_case("<br")) else {
        return false;
    };
    !tag[rest.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped += "&amp;",
            '>' => escaped += "&gt;",
            '<' => escaped += "&lt;",
            '"' => escaped += "&quot;",
            '\'' => escaped += "&#39;",
            _ => escaped.push(c),
        }
    }
    escaped
}

/// Whether jQuery takes the text for HTML: if it has a `<` or a character reference.
fn is_html(text: &str) -> bool {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.contains('<')
        || text.match_indices('&').any(|(i, _)| {
            let name = &text[i + 1..];
            let name = name.strip_prefix('#').unwrap_or(name);
            name.trim_start_matches(is_word).starts_with(';') && name.starts_with(is_word)
        })
}

/// The start and end of the HTML that jQuery puts around HTML whose first tag it finds is
/// `tag`, and in how many elements the content then is.
fn wrapper(tag: &str) -> (&'static str, &'static str, usize) {
    match tag {
        "thead" | "tbody" | "tfoot" | "colgroup" | "caption" => ("<table>", "</table>", 1),
        "col" => ("<table><colgroup>", "</colgroup></table>", 2),
        "tr" => ("<table><tbody>", "</tbody></table>", 2),
        "td" | "th" => ("<table><tbody><tr>", "</tr></tbody></table>", 3),
        _ => ("", "", 0),
    }
}

/// The name of the first tag that jQuery finds in the HTML. The jQuery of Harlowe 3.0 does not
/// find one of a single letter.
fn first_tag(html: &str, dialect: Dialect) -> Option<String> {
    html.match_indices('<').find_map(|(i, _)| {
        let name = &html[i + 1..];
        let end = name.find(['/', '\0', '>', ' ', '\t', '\r', '\n', '\u{c}']);
        let name = &name[..end.unwrap_or(name.len())];
        (name.starts_with(|c: char| c.is_ascii_alphabetic()) && (name.len() > 1 || !dialect.is_3_0))
            .then(|| name.to_lowercase())
    })
}

/// jQuery's `parseHTML`, with the elements that stand for expressions and hooks replaced.
fn parse_html(html: &str, dialect: Dialect, renderer: &mut Renderer) -> Vec<Shown> {
    if html.is_empty() {
        return Vec::new();
    }
    if !is_html(html) {
        return vec![Shown::Text(html.to_string())];
    }
    let tag = first_tag(html, dialect).unwrap_or_default();
    // The jQuery of Harlowe 3.0 changes these.
    if dialect.is_3_0 && (html.contains("/>") || matches!(&*tag, "option" | "optgroup")) {
        renderer
            .unsupported
            .push("an empty element (`/>`) or an option of a list in Harlowe 3.0".to_string());
    }
    let (start, end, depth) = wrapper(&tag);
    let context = QualName::new(None, ns!(html), local_name!("div"));
    let mut options = ParseOpts::default();
    options.tokenizer.discard_bom = false;
    let parser = html5ever::parse_fragment(Dom::new(), options, context, Vec::new(), true);
    let document = parser.one(StrTendril::from(format!("{start}{html}{end}")));
    // The content is in an `html` element in the document.
    let mut parent = document.children.borrow().last().cloned();
    for _ in 0..depth {
        parent = parent.and_then(|node| node.children.borrow().last().cloned());
    }
    let Some(parent) = parent else {
        renderer
            .unsupported
            .push(format!("`<{tag}>` where a browser drops it"));
        return Vec::new();
    };
    let shown = shown_nodes(&parent, renderer);
    // A browser dropped the element, or read it as part of a tag that the text has the start of.
    if renderer.expressions.iter().any(Option::is_some)
        || renderer.hooks.iter().any(Option::is_some)
    {
        renderer
            .unsupported
            .push("a macro, variable, link or hook in an HTML tag".to_string());
    }
    shown
}

fn shown_nodes(parent: &Node, renderer: &mut Renderer) -> Vec<Shown> {
    let mut shown = Vec::new();
    for node in parent.children.borrow().iter() {
        let (name, attrs) = match &node.data {
            Data::Text(text) => {
                shown.push(Shown::Text(text.borrow().to_string()));
                continue;
            }
            Data::Element { name, attrs } => (name, attrs.borrow()),
            Data::Other => continue,
        };
        let index = |attr: &str| {
            let attr = attrs.iter().find(|a| &*a.name.local == attr)?;
            attr.value.parse::<usize>().ok()
        };
        // Tags of these names in the text are refused, so these are the renderer's.
        match &*name.local {
            "tw-expression" => {
                let token = index("code").and_then(|i| renderer.expressions.get_mut(i)?.take());
                shown.extend(token.map(Shown::Expression));
            }
            "tw-hook" => {
                shown.extend(index("source").and_then(|i| renderer.hooks.get_mut(i)?.take()));
            }
            _ if name.ns != ns!(html) || name.expanded() == expanded_name!(html "template") => {
                let tag = &name.local;
                shown.push(Shown::Unsupported(format!("`<{tag}>` markup")));
            }
            tag => shown.push(Shown::Element {
                tag: tag.to_string(),
                attrs: attrs
                    .iter()
                    .map(|attr| (attr.name.local.to_string(), attr.value.to_string()))
                    .collect(),
                children: shown_nodes(node, renderer),
            }),
        }
    }
    shown
}

/// The document that the HTML parser builds.
struct Dom {
    document: Rc<Node>,
}

struct Node {
    parent: RefCell<Option<Weak<Node>>>,
    children: RefCell<Vec<Rc<Node>>>,
    data: Data,
}

enum Data {
    Text(RefCell<StrTendril>),
    Element {
        name: QualName,
        attrs: RefCell<Vec<Attribute>>,
    },
    /// The document, a comment or a processing instruction.
    Other,
}

impl Dom {
    fn new() -> Self {
        Self {
            document: Node::new(Data::Other),
        }
    }
}

impl Node {
    fn new(data: Data) -> Rc<Self> {
        Rc::new(Self {
            parent: RefCell::new(None),
            children: RefCell::new(Vec::new()),
            data,
        })
    }

    fn position(self: &Rc<Self>) -> Option<(Rc<Self>, usize)> {
        let parent = self.parent.borrow().as_ref()?.upgrade()?;
        let index = parent
            .children
            .borrow()
            .iter()
            .position(|child| Rc::ptr_eq(child, self))?;
        Some((parent, index))
    }

    fn insert(self: &Rc<Self>, index: usize, child: NodeOrText<Rc<Self>>) {
        let child = match child {
            NodeOrText::AppendNode(node) => node,
            NodeOrText::AppendText(text) => {
                let before = index
                    .checked_sub(1)
                    .map(|i| self.children.borrow()[i].clone());
                if let Some(Data::Text(before)) = before.as_ref().map(|node| &node.data) {
                    before.borrow_mut().push_tendril(&text);
                    return;
                }
                Self::new(Data::Text(RefCell::new(text)))
            }
        };
        *child.parent.borrow_mut() = Some(Rc::downgrade(self));
        self.children.borrow_mut().insert(index, child);
    }
}

impl TreeSink for Dom {
    type Handle = Rc<Node>;
    type Output = Rc<Node>;
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) -> Rc<Node> {
        self.document
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> Rc<Node> {
        self.document.clone()
    }

    fn elem_name<'a>(&'a self, target: &'a Rc<Node>) -> ExpandedName<'a> {
        match &target.data {
            Data::Element { name, .. } => name.expanded(),
            _ => unreachable!("the parser asks for the name of elements only"),
        }
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> Rc<Node> {
        Node::new(Data::Element {
            name,
            attrs: RefCell::new(attrs),
        })
    }

    fn create_comment(&self, _text: StrTendril) -> Rc<Node> {
        Node::new(Data::Other)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Rc<Node> {
        Node::new(Data::Other)
    }

    fn append(&self, parent: &Rc<Node>, child: NodeOrText<Rc<Node>>) {
        let end = parent.children.borrow().len();
        parent.insert(end, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Rc<Node>,
        prev_element: &Rc<Node>,
        child: NodeOrText<Rc<Node>>,
    ) {
        if element.position().is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    /// The content of a `template` stays in it, which is refused.
    fn get_template_contents(&self, target: &Rc<Node>) -> Rc<Node> {
        target.clone()
    }

    fn same_node(&self, x: &Rc<Node>, y: &Rc<Node>) -> bool {
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Rc<Node>, new_node: NodeOrText<Rc<Node>>) {
        if let NodeOrText::AppendNode(node) = &new_node {
            self.remove_from_parent(node);
        }
        if let Some((parent, index)) = sibling.position() {
            parent.insert(index, new_node);
        }
    }

    fn add_attrs_if_missing(&self, target: &Rc<Node>, attrs: Vec<Attribute>) {
        if let Data::Element {
            attrs: existing, ..
        } = &target.data
        {
            let mut existing = existing.borrow_mut();
            for attr in attrs {
                if existing.iter().all(|a| a.name != attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Rc<Node>) {
        if let Some((parent, index)) = target.position() {
            parent.children.borrow_mut().remove(index);
            *target.parent.borrow_mut() = None;
        }
    }

    fn reparent_children(&self, node: &Rc<Node>, new_parent: &Rc<Node>) {
        for child in node.children.borrow_mut().drain(..) {
            *child.parent.borrow_mut() = Some(Rc::downgrade(new_parent));
            new_parent.children.borrow_mut().push(child);
        }
    }
}
