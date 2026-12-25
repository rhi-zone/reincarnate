//! Parser for SugarCube passage source text.
//!
//! It finds markup where SugarCube's `Wikifier` finds it. The wikifier looks for the first
//! match of an alternation of its parsers' patterns, shows the text before the match, and
//! lets the parser that matched handle the rest: [`Parser::wikify_until`] is that loop, and
//! [`Parser::markup_at`] tries the patterns in the order SugarCube has them. A parser of
//! nested content runs the same loop with a terminator, which wins over markup that starts
//! at the same place. Without its terminator, the content runs to the end of the text.
//!
//! The content of a macro is a text of its own, so what starts a line starts there too.
//!
//! The patterns are those of 2.36.1 and 2.31.1, read from the format's code in stories
//! ([`Dialect`] has the differences).
//!
//! Markup that has no translation becomes [`NodeKind::Unsupported`]. Errors in the source
//! are accumulated in `PassageAst.errors` and parsing continues.

use std::rc::Rc;

use super::ast::*;
use super::macros::{self, MacroKind};
use crate::html_util;

/// The elements in which SugarCube ignores line breaks (`htmlTag` parser, `nobrTags`).
const NOBR_TAGS: &[&str] = &[
    "audio", "colgroup", "datalist", "dl", "figure", "meter", "ol", "optgroup", "picture",
    "progress", "ruby", "select", "table", "tbody", "tfoot", "thead", "tr", "ul", "video",
];

/// The elements without content (`htmlTag` parser, `voidTags`).
const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "menuitem",
    "meta", "param", "source", "track", "wbr",
];

/// The elements after which block markup may start (`Wikifier.helpers.hasBlockContext`).
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "br",
    "center",
    "div",
    "dl",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

/// How deep markup may nest. SugarCube has the limit of the JavaScript stack.
const MAX_DEPTH: usize = 100;

/// What differs between the versions of SugarCube whose parsers are known. `None` is a
/// version that is not one of them, for which markup that they read differently is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialect {
    /// The version is 2.36.1, which skips JavaScript comments in the arguments of a macro
    /// and has custom elements. 2.31.1 does neither.
    is_2_36: Option<bool>,
}

impl Dialect {
    pub fn of_version(version: &str) -> Self {
        Self {
            is_2_36: match version {
                "2.36.1" => Some(true),
                "2.31.1" => Some(false),
                _ => None,
            },
        }
    }
}

/// Parse a SugarCube passage source string into an AST.
pub fn parse(source: &str, dialect: Dialect) -> PassageAst {
    let mut parser = Parser {
        src: source.into(),
        dialect,
        errors: Vec::new(),
        depth: 0,
    };
    let mut body = Vec::new();
    if source.contains(['\r', '\u{2028}', '\u{2029}']) {
        // `^`, `$` and `.` stop at these, `\n` does not match them.
        body.push(Node {
            kind: NodeKind::Unsupported("a line terminator other than a line feed".to_string()),
            span: Span::new(0, source.len()),
        });
    } else {
        body = parser.wikify(Text::new(0, source.len()), &mut Output::fragment());
    }
    PassageAst {
        body,
        errors: parser.errors,
        source: parser.src.to_string(),
    }
}

/// A range of the source that SugarCube wikifies on its own.
#[derive(Debug, Clone, Copy)]
struct Text {
    start: usize,
    end: usize,
}

impl Text {
    fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// Whether block markup may start after what is in an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockContext {
    Yes,
    No,
    /// It depends on what a macro shows.
    Unknown,
}

/// The element that markup is put in.
#[derive(Debug, Clone)]
struct Output {
    /// `None` in a document fragment.
    tag: Option<String>,
    block: BlockContext,
    /// SugarCube ignores line breaks in the element.
    nobr: bool,
}

impl Output {
    fn fragment() -> Self {
        Self {
            tag: None,
            block: BlockContext::Yes,
            nobr: false,
        }
    }

    /// A new element, in which line breaks are what they are here.
    fn child(&self, tag: &str) -> Self {
        Self {
            tag: Some(tag.to_string()),
            block: BlockContext::Yes,
            nobr: self.nobr,
        }
    }
}

/// What ends nested content.
#[derive(Debug, Clone)]
enum Terminator {
    Literal(&'static str),
    /// `^<<<\n`
    BlockQuote,
    /// `\n?@@`
    BlockStyle,
    /// The closing tag of the element with this name, in any case.
    ClosingTag(String),
}

/// The macro tag at a `<<`.
#[derive(Debug, Clone)]
struct Tag {
    /// With the `/` of a closing tag.
    name: String,
    args: Text,
    start: usize,
    end: usize,
}

/// The components of `[[...]]` or `[img[...]]` markup.
#[derive(Debug, Default)]
struct SquareBracketed {
    text: Option<Text>,
    /// The passage of a link, or the link of an image.
    link: Option<Text>,
    source: Option<Text>,
    setter: Option<Text>,
    end: usize,
}

struct Parser {
    /// The passage, followed by the texts that `<<nobr>>` makes of its contents.
    src: Rc<str>,
    dialect: Dialect,
    errors: Vec<ParseError>,
    depth: usize,
}

impl Parser {
    fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.errors.push(ParseError {
            span,
            message: msg.into(),
        });
    }

    /// `new Wikifier(output, text)`
    fn wikify(&mut self, text: Text, out: &mut Output) -> Vec<Node> {
        self.wikify_until(text, text.start, None, out).0
    }

    /// `Wikifier#subWikify`: the content from `pos` to `terminator`, and where what follows
    /// it starts.
    fn wikify_until(
        &mut self,
        text: Text,
        mut pos: usize,
        terminator: Option<&Terminator>,
        out: &mut Output,
    ) -> (Vec<Node>, usize) {
        let mut nodes = Nodes::default();
        if self.depth == MAX_DEPTH {
            nodes.unsupported(pos, text.end, "markup that is nested this deep");
            return (nodes.0, text.end);
        }
        self.depth += 1;
        while pos < text.end {
            if let Some(end) = terminator.and_then(|t| self.terminator_at(text, pos, t)) {
                self.depth -= 1;
                return (nodes.0, end);
            }
            pos = match self.markup_at(text, pos, out, &mut nodes) {
                Some(end) => end,
                None => {
                    let len = self.char_at(pos).len_utf8();
                    self.show(text, pos, pos + len, out, &mut nodes);
                    pos + len
                }
            };
        }
        self.depth -= 1;
        (nodes.0, text.end)
    }

    fn char_at(&self, pos: usize) -> char {
        self.src[pos..].chars().next().expect("in the source")
    }

    /// Show a part of the source as it is.
    fn show(&self, _: Text, start: usize, end: usize, out: &mut Output, nodes: &mut Nodes) {
        nodes.text(start, end, &self.src[start..end]);
        out.block = BlockContext::No;
    }

    fn at_line_start(&self, text: Text, pos: usize) -> bool {
        pos == text.start || self.src.as_bytes()[pos - 1] == b'\n'
    }

    fn terminator_at(&self, text: Text, pos: usize, terminator: &Terminator) -> Option<usize> {
        let rest = &self.src[pos..text.end];
        let len = match terminator {
            Terminator::Literal(s) => rest.starts_with(s).then_some(s.len()),
            Terminator::BlockQuote => {
                (self.at_line_start(text, pos) && rest.starts_with("<<<\n")).then_some(4)
            }
            Terminator::BlockStyle => [("\n@@", 3), ("@@", 2)]
                .into_iter()
                .find_map(|(s, len)| rest.starts_with(s).then_some(len)),
            Terminator::ClosingTag(name) => closing_tag_len(rest, name),
        }?;
        Some(pos + len)
    }

    /// Handle the markup that starts at `pos`, if any does, and return where what follows it
    /// starts.
    fn markup_at(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> Option<usize> {
        let src = self.src.clone();
        let rest = &src[pos..text.end];
        let line_start = self.at_line_start(text, pos);
        let first = rest.chars().next()?;
        match first {
            '<' => {
                if line_start && rest.starts_with("<<<\n") {
                    return Some(self.block_quote(text, pos, out, nodes));
                }
                if rest.starts_with("<<") {
                    return Some(self.macro_at(text, pos, out, nodes));
                }
                self.angle_bracket(text, pos, out, nodes)
            }
            '>' if line_start => Some(self.quoted_lines(text, pos, out, nodes)),
            '[' => {
                let bytes = rest.as_bytes();
                if bytes.get(1) == Some(&b'[') && bytes.get(2).is_some_and(|&b| b != b'[') {
                    return Some(self.link(text, pos, out, nodes));
                }
                let len = image_prefix_len(rest)?;
                Some(self.image(text, pos, len, out, nodes))
            }
            '{' if rest.starts_with("{{{") => {
                if line_start && rest.starts_with("{{{\n") {
                    return Some(self.code_block(text, pos, out, nodes));
                }
                let end = rest.find("}}}").filter(|&end| end >= 3);
                Some(match end {
                    Some(end) => {
                        let code = text_node(pos + 3, pos + end, &rest[3..end]);
                        nodes.element(pos, pos + end + 3, "code", &[], code);
                        out.block = BlockContext::No;
                        pos + end + 3
                    }
                    None => pos + 3,
                })
            }
            '\'' | '/' | '_' | '^' | '~' | '=' => {
                const FORMATS: [(&str, &str); 6] = [
                    ("''", "strong"),
                    ("//", "em"),
                    ("__", "u"),
                    ("^^", "sup"),
                    ("~~", "sub"),
                    ("==", "s"),
                ];
                for (mark, tag) in FORMATS {
                    if rest.starts_with(mark) {
                        let end = Terminator::Literal(mark);
                        let mut inner = out.child(tag);
                        let (content, end) =
                            self.wikify_until(text, pos + 2, Some(&end), &mut inner);
                        nodes.element(pos, end, tag, &[], content);
                        out.block = BlockContext::No;
                        return Some(end);
                    }
                }
                match first {
                    '/' => comment_len(rest).map(|len| pos + len),
                    '_' => self.variable(pos, rest, out, nodes),
                    _ => None,
                }
            }
            '@' if rest.starts_with("@@") => Some(self.custom_style(text, pos, out, nodes)),
            '"' if rest.starts_with("\"\"\"") => {
                Some(self.verbatim(pos, rest, 3, "\"\"\"", out, nodes))
            }
            '-' if rest.starts_with("--") => {
                let dashes = rest.bytes().take_while(|&b| b == b'-').count();
                let after = &rest[dashes..];
                if line_start && dashes >= 4 && (after.is_empty() || after.starts_with('\n')) {
                    let end = pos + dashes + after.starts_with('\n') as usize;
                    nodes.void(pos, end, "hr");
                    out.block = BlockContext::Yes;
                    return Some(end);
                }
                nodes.text(pos, pos + 2, "\u{2014}");
                out.block = BlockContext::No;
                Some(pos + 2)
            }
            '$' if rest.starts_with("$$") => {
                nodes.text(pos, pos + 2, "$");
                out.block = BlockContext::No;
                Some(pos + 2)
            }
            '$' => self.variable(pos, rest, out, nodes),
            // Only story JavaScript, which is refused, defines templates. The name of one
            // that is not defined is shown as it is, and other markup does not start in it.
            '?' => {
                let len = template_name_len(&rest[1..])?;
                self.show(text, pos, pos + 1 + len, out, nodes);
                Some(pos + 1 + len)
            }
            '!' if line_start => {
                let level = rest.bytes().take(6).take_while(|&b| b == b'!').count();
                let tag = ["h1", "h2", "h3", "h4", "h5", "h6"][level - 1];
                let mut heading = out.child(tag);
                Some(
                    self.block_markup(text, pos, level, "a heading", out, nodes, |p, nodes| {
                        let (content, end) = p.wikify_until(
                            text,
                            pos + level,
                            Some(&Terminator::Literal("\n")),
                            &mut heading,
                        );
                        nodes.element(pos, end, tag, &[], content);
                        end
                    }),
                )
            }
            '|' if line_start => {
                let line = rest.split('\n').next().unwrap_or_default();
                let row = line.strip_suffix(['f', 'h', 'c', 'k']).unwrap_or(line);
                if row.len() < 2 || !row.ends_with('|') {
                    return None;
                }
                Some(
                    self.block_markup(text, pos, line.len(), "a table", out, nodes, |_, nodes| {
                        nodes.unsupported(pos, pos + line.len(), "table markup (`|...|`)");
                        pos + line.len()
                    }),
                )
            }
            '*' | '#' if line_start => {
                let len = rest.chars().take_while(|&c| c == first).count();
                let item = out.child("li");
                Some(
                    self.block_markup(text, pos, len, "a list", out, nodes, |p, nodes| {
                        p.list(text, pos, &item, nodes)
                    }),
                )
            }
            '\\' => {
                let space = rest[1..].len() - trim_line_space(&rest[1..]).len();
                let after = &rest[1 + space..];
                if after.starts_with('\n') {
                    Some(pos + 1 + space + 1)
                } else if after.is_empty() {
                    Some(text.end)
                } else {
                    line_start.then_some(pos + 1)
                }
            }
            '\n' => {
                let after = trim_line_space(&rest[1..]);
                if after.starts_with('\\') {
                    return Some(text.end - after.len() + 1);
                }
                if !out.nobr {
                    nodes.line_break(pos, pos + 1);
                    out.block = BlockContext::Yes;
                }
                Some(pos + 1)
            }
            '&' => self.character_reference(text, pos, out, nodes),
            c if line_start && is_line_space(c) => {
                let after = trim_line_space(rest).strip_prefix('\\')?;
                let after = after.strip_prefix('\n').unwrap_or(after);
                Some(text.end - after.len())
            }
            _ => {
                let len = url_len(rest)?;
                let url = &rest[..len];
                let attrs = [
                    ("target", "_blank"),
                    ("class", "link-external"),
                    ("href", url),
                    ("tabindex", "0"),
                ];
                nodes.element(pos, pos + len, "a", &attrs, text_node(pos, pos + len, url));
                out.block = BlockContext::No;
                Some(pos + len)
            }
        }
    }

    /// Markup that starts with `<` and is not a macro.
    fn angle_bracket(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> Option<usize> {
        let src = self.src.clone();
        let rest = &src[pos..text.end];
        if starts_with_ignoring_case(rest, "<nowiki>") {
            return Some(self.verbatim(pos, rest, "<nowiki>".len(), "</nowiki>", out, nodes));
        }
        if let Some(len) = simple_tag_len(rest, "hr") {
            let end = pos + len + rest[len..].starts_with('\n') as usize;
            nodes.void(pos, end, "hr");
            out.block = BlockContext::Yes;
            return Some(end);
        }
        if let Some(len) = comment_len(rest) {
            return Some(pos + len);
        }
        if let Some(len) = simple_tag_len(rest, "br") {
            if !out.nobr {
                nodes.line_break(pos, pos + len);
                out.block = BlockContext::Yes;
            }
            return Some(pos + len);
        }
        for (start, end) in [
            ("<?xml", "?>"),
            ("<html>", ""),
            ("<script", ">"),
            ("<style", ">"),
        ]
        .into_iter()
        .chain([("<svg", ">")])
        {
            let close = rest.find('>').map_or("", |close| &rest[..=close]);
            if starts_with_ignoring_case(rest, start) && close.ends_with(end) && !close.is_empty() {
                let what = format!(
                    "`{start}` markup (SugarCube does not wikify what is in it, and how much that \
                     is depends on its closing tag)"
                );
                nodes.unsupported(pos, pos + close.len(), what);
                out.block = BlockContext::Unknown;
                return Some(pos + close.len());
            }
        }
        self.html_tag(text, pos, out, nodes)
    }

    /// Block markup, whose pattern matched `len` bytes: `handle` handles it where it may
    /// start, and elsewhere those bytes are shown as they are.
    #[allow(clippy::too_many_arguments)]
    fn block_markup(
        &mut self,
        text: Text,
        pos: usize,
        len: usize,
        what: &str,
        out: &mut Output,
        nodes: &mut Nodes,
        handle: impl FnOnce(&mut Self, &mut Nodes) -> usize,
    ) -> usize {
        match out.block {
            BlockContext::Yes => {
                let end = handle(self, nodes);
                out.block = BlockContext::Yes;
                end
            }
            BlockContext::No => {
                self.show(text, pos, pos + len, out, nodes);
                pos + len
            }
            BlockContext::Unknown => {
                let what = format!(
                    "{what}, which is only markup if what a macro shows before it \
                                    ends in a line break or a block"
                );
                nodes.unsupported(pos, pos + len, what);
                pos + len
            }
        }
    }

    /// `<<<`, content and `<<<`, on lines of their own.
    fn block_quote(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> usize {
        let mut quote = out.child("blockquote");
        self.block_markup(text, pos, 4, "a block quote", out, nodes, |p, nodes| {
            let (content, end) =
                p.wikify_until(text, pos + 4, Some(&Terminator::BlockQuote), &mut quote);
            nodes.element(pos, end, "blockquote", &[], content);
            end
        })
    }

    /// Lines that start with `>`.
    fn quoted_lines(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> usize {
        let level_at = |p: &Self, pos: usize| {
            let rest = &p.src.as_bytes()[pos..text.end];
            rest.iter().take_while(|&&b| b == b'>').count()
        };
        let line = out.child("blockquote");
        let level = level_at(self, pos);
        self.block_markup(text, pos, level, "a quote", out, nodes, |p, nodes| {
            let mut tree = Nested::default();
            let mut next = pos;
            loop {
                let level = level_at(p, next);
                if level == 0 || !p.at_line_start(text, next) {
                    break;
                }
                tree.set_level(level, "blockquote");
                // The lines before this one end in a line break or a block.
                let (mut content, end) = p.wikify_until(
                    text,
                    next + level,
                    Some(&Terminator::Literal("\n")),
                    &mut line.clone(),
                );
                content.push(Node {
                    kind: NodeKind::LineBreak,
                    span: Span::new(end, end),
                });
                tree.push(content);
                next = end;
            }
            nodes.0.extend(tree.finish());
            next
        })
    }

    /// Lines that start with `*` or `#`. Each run of lines is one list markup, whatever the
    /// marks are.
    fn list(&mut self, text: Text, pos: usize, item: &Output, nodes: &mut Nodes) -> usize {
        let mut tree = Nested::default();
        let mut next = pos;
        while next < text.end && self.at_line_start(text, next) {
            let rest = &self.src.as_bytes()[next..text.end];
            let mark = rest[0];
            if !matches!(mark, b'*' | b'#') {
                break;
            }
            let level = rest.iter().take_while(|&&b| b == mark).count();
            tree.set_level(level, if mark == b'#' { "ol" } else { "ul" });
            let (content, end) = self.wikify_until(
                text,
                next + level,
                Some(&Terminator::Literal("\n")),
                &mut item.clone(),
            );
            tree.push(vec![Node {
                kind: NodeKind::Element {
                    tag: "li".to_string(),
                    attrs: Vec::new(),
                    dynamic_attrs: Vec::new(),
                    children: Some(content),
                },
                span: Span::new(next, end),
            }]);
            next = end;
        }
        nodes.0.extend(tree.finish());
        next
    }

    /// `{{{`, lines and `}}}`, on lines of their own. Without the last, `{{{` and its line
    /// break are dropped.
    fn code_block(&mut self, text: Text, pos: usize, out: &mut Output, nodes: &mut Nodes) -> usize {
        let content = pos + 4;
        let mut line = content;
        while let Some(len) = self.src[line..text.end].find('\n') {
            line += len + 1;
            let rest = &self.src[line..text.end];
            if let Some(after) = rest.strip_prefix("}}}") {
                if after.is_empty() || after.starts_with('\n') {
                    let end = text.end - after.len() + after.starts_with('\n') as usize;
                    let mut code = Nodes::default();
                    let lines = text_node(content, line, &self.src[content..line]);
                    code.element(pos, end, "code", &[], lines);
                    nodes.element(pos, end, "pre", &[], code.0);
                    out.block = BlockContext::Yes;
                    return end;
                }
            }
        }
        content
    }

    /// Text that is shown as it is. Without its end, `open` bytes are dropped.
    fn verbatim(
        &mut self,
        pos: usize,
        rest: &str,
        open: usize,
        close: &str,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> usize {
        let Some(len) = find_ignoring_case(&rest[open..], close) else {
            return pos + open;
        };
        let content = &rest[open..open + len];
        let end = pos + open + len + close.len();
        let children = text_node(pos + open, pos + open + len, content);
        nodes.element(pos, end, "span", &[("class", "verbatim")], children);
        out.block = BlockContext::No;
        end
    }

    /// `@@`, `name:value;` and `.class#id;` items, content and `@@`.
    fn custom_style(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> usize {
        let src = self.src.clone();
        let mut content = pos + 2;
        let mut classes: Vec<&str> = Vec::new();
        let mut id = None;
        while let Some((len, item)) = inline_css_item(&src[content..text.end]) {
            content += len;
            let Some(names) = item else {
                nodes.unsupported(
                    pos,
                    content,
                    "`@@` markup with a CSS property (what the browser makes of the value is \
                     not known here)",
                );
                continue;
            };
            for name in names {
                match name.split_at(1) {
                    (".", class) if classes.contains(&class) => {}
                    (".", class) => classes.push(class),
                    (_, name) => id = Some(name),
                }
            }
        }
        if classes.is_empty() && id.is_none() {
            classes.push("marked");
        }
        let rest = &src[content..text.end];
        let blank = &rest[..rest.len() - rest.trim_start_matches(is_space).len()];
        let (tag, terminator) = match blank.rfind('\n') {
            Some(last) => {
                content += last + 1;
                ("div", Terminator::BlockStyle)
            }
            None => ("span", Terminator::Literal("@@")),
        };
        let class = classes.join(" ");
        let mut attrs = Vec::new();
        if !classes.is_empty() {
            attrs.push(("class", class.as_str()));
        }
        attrs.extend(id.map(|id| ("id", id)));
        let mut inner = out.child(tag);
        let (children, end) = self.wikify_until(text, content, Some(&terminator), &mut inner);
        nodes.element(pos, end, tag, &attrs, children);
        out.block = block_context_after(tag);
        end
    }

    /// `&name;` or `&#number;`
    fn character_reference(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> Option<usize> {
        let rest = &self.src[pos + 1..text.end];
        let rest = rest.strip_prefix('#').unwrap_or(rest);
        let name = rest.find(|c: char| !c.is_ascii_alphanumeric())?;
        if rest.as_bytes()[name] != b';' || name < 2 {
            return None;
        }
        let end = text.end - rest.len() + name + 1;
        if name > 8 {
            // 2.36 also takes a reference to a combining mark with any number of zeros
            // before it.
            let digits = rest.strip_prefix('x').unwrap_or(rest);
            if !digits.starts_with('0') {
                return None;
            }
            nodes.unsupported(pos, end, "a character reference with leading zeros");
            return Some(end);
        }
        nodes.text(pos, end, &html_util::decode_text(&self.src[pos..end]));
        out.block = BlockContext::No;
        Some(end)
    }

    /// `$name` or `_name` and the properties of it that the pattern takes. A variable
    /// without a value is shown as it is written.
    fn variable(
        &mut self,
        pos: usize,
        rest: &str,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> Option<usize> {
        let len = variable_len(rest)?;
        nodes.push(
            pos,
            pos + len,
            NodeKind::VarInterp(Expr::new(pos, pos + len)),
        );
        out.block = BlockContext::Unknown;
        Some(pos + len)
    }

    // ── Links and images ───────────────────────────────────────────────

    /// `Wikifier.helpers.parseSquareBracketedMarkup` after its first two brackets, or
    /// `None` if the markup is malformed.
    fn square_bracketed(
        &self,
        text: Text,
        mut pos: usize,
        is_link: bool,
    ) -> Option<SquareBracketed> {
        #[derive(Clone, Copy, PartialEq)]
        enum Part {
            Core,
            ImageLink,
            Setter,
        }
        let bytes = &self.src.as_bytes()[..text.end];
        let mut found = SquareBracketed::default();
        let mut part = Part::Core;
        let mut start = pos;
        // Whether the core has a `|`, `->` or `<-` yet, and whether it is the last.
        let mut delimited = None;
        let mut depth = 2;
        loop {
            let at = pos;
            pos += 1;
            match *bytes.get(at)? {
                b'\n' => return None,
                quote @ b'"' => pos = skip_quoted(bytes, pos, quote)?,
                quote @ b'\'' if part == Part::Setter => pos = skip_quoted(bytes, pos, quote)?,
                b'|' if part == Part::Core && delimited.is_none() => {
                    found.text = Some(Text::new(start, at));
                    delimited = Some(false);
                    start = pos;
                }
                b'-' if part == Part::Core
                    && delimited.is_none()
                    && bytes.get(pos) == Some(&b'>') =>
                {
                    found.text = Some(Text::new(start, at));
                    delimited = Some(false);
                    pos += 1;
                    start = pos;
                }
                b'<' if part == Part::Core
                    && delimited.is_none()
                    && bytes.get(pos) == Some(&b'-') =>
                {
                    let target = Some(Text::new(start, at));
                    if is_link {
                        found.link = target;
                    } else {
                        found.source = target;
                    }
                    delimited = Some(true);
                    pos += 1;
                    start = pos;
                }
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth != 1 {
                        continue;
                    }
                    let component = Some(Text::new(start, at));
                    let field = match part {
                        Part::Core if delimited == Some(true) => &mut found.text,
                        Part::Core if is_link => &mut found.link,
                        Part::Core => &mut found.source,
                        Part::ImageLink => &mut found.link,
                        Part::Setter => &mut found.setter,
                    };
                    *field = component;
                    match bytes.get(pos)? {
                        b']' => {
                            found.end = pos + 1;
                            return Some(found);
                        }
                        b'[' if part != Part::Setter => {
                            part = if part == Part::Core && !is_link {
                                Part::ImageLink
                            } else {
                                Part::Setter
                            };
                            depth = 2;
                            pos += 1;
                            start = pos;
                        }
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
    }

    fn trimmed(&self, text: Text) -> Expr {
        trimmed_range(&self.src, text)
    }

    /// `[[passage]]`, `[[text|passage]]`, `[[text->passage]]` or `[[passage<-text]]`, each
    /// with or without `[setter]` before the last bracket.
    fn link(&mut self, text: Text, pos: usize, out: &mut Output, nodes: &mut Nodes) -> usize {
        let Some(markup) = self.square_bracketed(text, pos + 2, true) else {
            let end = pos + 2 + self.char_at(pos + 2).len_utf8();
            self.show(text, pos, end, out, nodes);
            return end;
        };
        let end = markup.end;
        let target = self.trimmed(markup.link.expect("a link has a passage"));
        let target_text = target.text(&self.src);
        out.block = BlockContext::No;
        if target_text.starts_with('~') {
            let what = "`[[~passage]]` (a link that is not external whatever its name is)";
            nodes.unsupported(pos, end, what);
            return end;
        }
        let shown = markup.text.map(|text| self.trimmed(text));
        let shown = shown.map_or(target_text, |shown| shown.text(&self.src));
        let link = LinkNode {
            text: LinkText::Plain(shown.to_string()),
            target: if target_text.starts_with(['$', '_']) {
                LinkTarget::Expr(Box::new(target.clone()))
            } else {
                LinkTarget::Name(target_text.to_string())
            },
            setter: markup.setter.map(|setter| self.trimmed(setter)),
        };
        nodes.push(pos, end, NodeKind::Link(link));
        end
    }

    /// `[img[source]]` or `[img[source][link]]`; `prefix` is the length of `[img[`.
    fn image(
        &mut self,
        text: Text,
        pos: usize,
        prefix: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> usize {
        let Some(markup) = self.square_bracketed(text, pos + prefix, false) else {
            self.show(text, pos, pos + prefix, out, nodes);
            return pos + prefix;
        };
        out.block = BlockContext::No;
        let text_of = |text: Text| self.trimmed(text).text(&self.src).to_string();
        let source = text_of(markup.source.expect("an image has a source"));
        let refused = if prefix > "[img[".len() {
            Some("`[<img[...]]` or `[>img[...]]` (an aligned image)")
        } else if markup.text.is_some() {
            Some("`[img[title|source]]` (an image with a title)")
        } else if markup.setter.is_some() {
            Some("`[img[source][link][setter]]` (an image with a link and a setter)")
        } else {
            None
        };
        match refused {
            Some(what) => nodes.unsupported(pos, markup.end, what),
            None => {
                let link = markup.link.map(text_of);
                nodes.push(pos, markup.end, NodeKind::Image { src: source, link });
            }
        }
        markup.end
    }

    // ── HTML ───────────────────────────────────────────────────────────

    fn html_tag(
        &mut self,
        text: Text,
        pos: usize,
        out: &mut Output,
        nodes: &mut Nodes,
    ) -> Option<usize> {
        let src = self.src.clone();
        let rest = &src[pos..text.end];
        let len = match self.dialect.is_2_36 {
            Some(custom_elements) => html_tag_len(rest, custom_elements)?,
            None => {
                let len = html_tag_len(rest, true);
                if len != html_tag_len(rest, false) {
                    let what = "an HTML tag that 2.31.1 and 2.36.1 of SugarCube read differently";
                    nodes.unsupported(pos, pos + 1, what);
                    return Some(pos + 1);
                }
                len?
            }
        };
        let raw = &rest[..len];
        let after = pos + len;
        // A browser takes only a letter for the start of a tag name.
        let info = html_util::tokenize_html_tag(raw)
            .filter(|_| raw[1..].starts_with(|c: char| c.is_ascii_alphabetic()));
        let Some(info) = info else {
            nodes.unsupported(
                pos,
                after,
                format!("`{raw}`, which is not a tag to a browser"),
            );
            return Some(after);
        };
        let tag = info.name;
        out.block = block_context_after(&tag);
        if let Some(reason) = html_util::tag_refusal(&tag, out.tag.as_deref()) {
            nodes.unsupported(pos, after, format!("`<{tag}>`: {reason}"));
        }
        let (dynamic_attrs, attrs): (Vec<_>, Vec<_>) = info
            .attrs
            .into_iter()
            .partition(|(name, _)| name.starts_with('@'));
        for (name, _) in &attrs {
            if name == "data-passage" || name.starts_with("sc-eval:") {
                let what = format!(
                    "`{name}` attribute of `<{tag}>` (SugarCube makes the element a link, or \
                     evaluates the value)"
                );
                nodes.unsupported(pos, after, what);
            } else if !html_util::is_attribute_name(name) {
                nodes.unsupported(pos, after, format!("`{name}` attribute of `<{tag}>`"));
            }
        }
        let dynamic_attrs = dynamic_attrs
            .into_iter()
            .map(|(name, value)| (name[1..].to_string(), value))
            .collect();
        let is_void = VOID_TAGS.contains(&tag.as_str()) || raw.ends_with("/>");
        let (children, end) = if is_void {
            (None, after)
        } else {
            let mut inner = out.child(&tag);
            inner.nobr = NOBR_TAGS.contains(&tag.as_str());
            let has_end = rest
                .match_indices("</")
                .any(|(at, _)| closing_tag_len(&rest[at..], &tag).is_some());
            if !has_end {
                let what = format!(
                    "`<{tag}>` without a closing tag, for which SugarCube shows an \
                                    error"
                );
                nodes.unsupported(pos, after, what);
                return Some(after);
            }
            let terminator = Terminator::ClosingTag(tag.clone());
            let (children, end) = self.wikify_until(text, after, Some(&terminator), &mut inner);
            (Some(children), end)
        };
        let element = NodeKind::Element {
            tag,
            attrs,
            dynamic_attrs,
            children,
        };
        nodes.push(pos, end, element);
        Some(end)
    }

    // ── Macros ─────────────────────────────────────────────────────────

    /// The macro tag at `pos`, which has a `<<`.
    fn macro_tag(&self, text: Text, pos: usize) -> Option<Tag> {
        let rest = &self.src[pos + 2..text.end];
        let name_len = if rest.starts_with(['=', '-']) {
            1
        } else {
            let slash = rest.starts_with('/') as usize;
            slash + template_name_len(&rest[slash..])?
        };
        let after = rest[name_len..].trim_start_matches(is_space);
        let args = text.end - after.len();
        let bytes = &self.src.as_bytes()[..text.end];
        let end = macro_args_end(bytes, args, self.dialect.is_2_36.unwrap_or(true))?;
        Some(Tag {
            name: rest[..name_len].to_string(),
            args: Text::new(args, end),
            start: pos,
            end: end + 2,
        })
    }

    /// `macro` parser, `parseBody`: the arguments and contents of a macro and of its child
    /// tags, and the end of its closing tag, or what is wrong with it.
    #[allow(clippy::type_complexity)]
    fn macro_payload(
        &self,
        text: Text,
        open: &Tag,
    ) -> Result<(Vec<(Tag, Text)>, usize), &'static str> {
        let children = macros::child_tags(&open.name);
        let closing = [format!("/{}", open.name), format!("end{}", open.name)];
        let mut payload = Vec::new();
        let mut current = open.clone();
        let mut depth = 1;
        let mut pos = open.end;
        while let Some(at) = self.src[pos..text.end].find("<<") {
            let Some(tag) = self.macro_tag(text, pos + at) else {
                pos += at + 2;
                continue;
            };
            pos = tag.end;
            let args = &self.src[tag.args.start..tag.args.end];
            if tag.name != open.name
                && tag.name.starts_with(['/', 'e'])
                && !args.trim_matches(is_space).is_empty()
            {
                // 2.36.1 does not take a closing tag with arguments for one.
                let is_closing = closing.contains(&tag.name);
                match self.dialect.is_2_36 {
                    Some(true) if is_closing => return Err("malformed closing tag"),
                    Some(true) if tag.name.starts_with("end") || tag.name.starts_with('/') => {
                        pos = tag.start + 2 + tag.name.len();
                        continue;
                    }
                    None if is_closing || tag.name.starts_with('/') => {
                        return Err("closing tag with arguments");
                    }
                    _ => {}
                }
            }
            if tag.name == open.name {
                depth += 1;
            } else if closing.contains(&tag.name) {
                depth -= 1;
                if depth == 0 {
                    let content = Text::new(current.end, tag.start);
                    payload.push((current, content));
                    return Ok((payload, tag.end));
                }
            } else if depth == 1 && children.contains(&tag.name.as_str()) {
                let content = Text::new(current.end, tag.start);
                payload.push((std::mem::replace(&mut current, tag), content));
            }
        }
        Err("unclosed block macro")
    }

    /// The markup at a `<<`.
    fn macro_at(&mut self, text: Text, pos: usize, out: &mut Output, nodes: &mut Nodes) -> usize {
        let Some(tag) = self.macro_tag(text, pos) else {
            self.show(text, pos, pos + 2, out, nodes);
            return pos + 2;
        };
        let args = &self.src[tag.args.start..tag.args.end];
        if self.dialect.is_2_36.is_none() && (args.contains("/*") || args.contains("//")) {
            let what = "arguments of a macro with a comment in them, which 2.31.1 and 2.36.1 of \
                        SugarCube read differently";
            nodes.unsupported(pos, tag.end, what);
        }
        if tag.name.starts_with('/') || macros::is_clause(&tag.name) {
            let what = if tag.name.starts_with('/') {
                "closing tag"
            } else {
                "clause"
            };
            self.error(
                Span::new(pos, tag.end),
                format!("orphaned {what}: <<{}>>", tag.name),
            );
            return tag.end;
        }
        let Some(kind @ (MacroKind::Block | MacroKind::Raw)) = macros::macro_kind(&tag.name) else {
            // A macro that is not built in is a call without content. Whether it is defined (a
            // `<<widget>>`) is decided at translation; a closing tag it would need is reported
            // as an orphaned closing tag.
            let args = self.macro_args(&tag);
            if !macros::shows_nothing(&tag.name) {
                out.block = BlockContext::Unknown;
            }
            let node = MacroNode {
                name: tag.name,
                args,
                clauses: Vec::new(),
            };
            nodes.push(pos, tag.end, NodeKind::Macro(node));
            return tag.end;
        };
        let (payload, end) = match self.macro_payload(text, &tag) {
            Ok(payload) => payload,
            Err(what) => {
                let what = format!("{what}: <<{}>>", tag.name);
                self.error(Span::new(pos, tag.end), what);
                return tag.end;
            }
        };
        let clauses = payload
            .into_iter()
            .map(|(clause, content)| {
                if kind == MacroKind::Raw {
                    let raw = self.src[content.start..content.end].to_string();
                    return MacroClause {
                        kind: clause.name,
                        args: MacroArgs::Raw(raw),
                        body: Vec::new(),
                        repeats_after_break: false,
                    };
                }
                let args = self.macro_args(&clause);
                let (body, repeats_after_break) = self.macro_content(&tag.name, content, out);
                MacroClause {
                    kind: clause.name,
                    args,
                    body,
                    repeats_after_break,
                }
            })
            .collect();
        // `<<nobr>>` always shows its content where it is.
        if tag.name != "nobr" && !macros::shows_nothing(&tag.name) {
            out.block = BlockContext::Unknown;
        }
        let node = MacroNode {
            name: tag.name,
            args: MacroArgs::None, // args are in the first clause
            clauses,
        };
        nodes.push(pos, end, NodeKind::Macro(node));
        end
    }

    /// The content of the macro `name` as its handler wikifies it, and whether `<<for>>`
    /// shows a line break before it in every iteration but the first.
    fn macro_content(&mut self, name: &str, content: Text, out: &mut Output) -> (Vec<Node>, bool) {
        match name {
            "if" => (self.wikify(content, &mut out.clone()), false),
            "for" => {
                let mut inner = out.clone();
                inner.block = BlockContext::Unknown;
                let src = &self.src[content.start..content.end];
                let src = src.strip_suffix('\n').unwrap_or(src);
                let end = content.start + src.len();
                let Some(first) = src.strip_prefix('\n') else {
                    return (
                        self.wikify(Text::new(content.start, end), &mut inner),
                        false,
                    );
                };
                let mut nodes = Nodes::default();
                if trim_line_space(first).starts_with('\\') {
                    nodes.unsupported(
                        content.start,
                        end,
                        "a line continuation at the start of `<<for>>`, which its first \
                         iteration reads differently from the others",
                    );
                }
                let break_shows = !inner.nobr;
                nodes
                    .0
                    .extend(self.wikify(Text::new(content.start + 1, end), &mut inner));
                (nodes.0, break_shows)
            }
            "nobr" => {
                let lines: Vec<&str> = self.src[content.start..content.end]
                    .split('\n')
                    .filter(|line| !line.is_empty())
                    .collect();
                let joined = lines.join(" ");
                let start = self.src.len();
                self.src = format!("{}{joined}", self.src).into();
                (self.wikify(Text::new(start, self.src.len()), out), false)
            }
            "silently" => {
                let trimmed = self.trimmed(content);
                let text = Text::new(trimmed.start, trimmed.end);
                (self.wikify(text, &mut self.inner_fragment(out)), false)
            }
            _ => (self.wikify(content, &mut self.inner_fragment(out)), false),
        }
    }

    /// The document fragment that a macro in `out` makes for its content.
    fn inner_fragment(&self, out: &Output) -> Output {
        Output {
            nobr: out.nobr,
            ..Output::fragment()
        }
    }

    /// Parse the arguments of a macro tag.
    fn macro_args(&self, tag: &Tag) -> MacroArgs {
        let base = tag.args.start;
        let args = &self.src[base..tag.args.end];
        if args.trim().is_empty() {
            return match tag.name.as_str() {
                "widget" => MacroArgs::WidgetDef {
                    name: String::new(),
                },
                _ => MacroArgs::None,
            };
        }
        match tag.name.as_str() {
            "set" | "unset" | "capture" => MacroArgs::AssignList(split_assignment_list(args, base)),
            "run" | "if" | "elseif" | "print" | "=" | "-" => {
                MacroArgs::Expr(make_trimmed_expr(args, base))
            }
            "switch" => MacroArgs::Switch(make_trimmed_expr(args, base)),
            // `textbox` and the like take the same tokens (`parseArgs`).
            "case" | "textbox" | "textarea" | "numberbox" | "checkbox" | "radiobutton" => {
                MacroArgs::CaseValues(split_case_values(args, base))
            }
            "for" => parse_for_args(args, base),
            "widget" => {
                let trimmed = args.trim();
                let quoted = ['"', '\'']
                    .into_iter()
                    .find_map(|quote| trimmed.strip_prefix(quote)?.strip_suffix(quote));
                MacroArgs::WidgetDef {
                    name: quoted.unwrap_or(trimmed).to_string(),
                }
            }
            "link" | "linkappend" | "linkprepend" | "linkreplace" | "button" => {
                parse_link_macro_args(args, base)
            }
            "back" | "return" | "goto" | "include" => parse_navigation_args(args, base),
            // Unknown macros, and those whose arguments are CSS selectors, durations or other
            // tokens that are not expressions.
            _ => MacroArgs::Raw(args.trim().to_string()),
        }
    }
}

/// The nodes of an element or a text.
#[derive(Default)]
struct Nodes(Vec<Node>);

impl Nodes {
    fn push(&mut self, start: usize, end: usize, kind: NodeKind) {
        self.0.push(Node {
            kind,
            span: Span::new(start, end),
        });
    }

    /// Add text to the text before it.
    fn text(&mut self, start: usize, end: usize, text: &str) {
        if let Some(Node {
            kind: NodeKind::Text(before),
            span,
        }) = self.0.last_mut()
        {
            before.push_str(text);
            span.end = end;
        } else {
            self.push(start, end, NodeKind::Text(text.to_string()));
        }
    }

    fn line_break(&mut self, start: usize, end: usize) {
        self.push(start, end, NodeKind::LineBreak);
    }

    fn unsupported(&mut self, start: usize, end: usize, what: impl Into<String>) {
        self.push(start, end, NodeKind::Unsupported(what.into()));
    }

    fn element(
        &mut self,
        start: usize,
        end: usize,
        tag: &str,
        attrs: &[(&str, &str)],
        children: Vec<Node>,
    ) {
        self.push(start, end, element(tag, attrs, Some(children)));
    }

    fn void(&mut self, start: usize, end: usize, tag: &str) {
        self.push(start, end, element(tag, &[], None));
    }
}

fn element(tag: &str, attrs: &[(&str, &str)], children: Option<Vec<Node>>) -> NodeKind {
    NodeKind::Element {
        tag: tag.to_string(),
        attrs: attrs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        dynamic_attrs: Vec::new(),
        children,
    }
}

fn text_node(start: usize, end: usize, text: &str) -> Vec<Node> {
    let mut nodes = Nodes::default();
    if !text.is_empty() {
        nodes.text(start, end, text);
    }
    nodes.0
}

/// Lists or quotes in one another, as the `list` and `quoteByLine` parsers build them from
/// the levels of the lines.
#[derive(Default)]
struct Nested {
    /// The nodes outside of the outermost element.
    root: Vec<Node>,
    /// The open elements, from the outermost.
    open: Vec<(&'static str, Vec<Node>)>,
    last_tag: &'static str,
}

impl Nested {
    fn set_level(&mut self, level: usize, tag: &'static str) {
        if level == self.open.len() && tag != self.last_tag {
            self.close();
        }
        while self.open.len() > level {
            self.close();
        }
        while self.open.len() < level {
            self.open.push((tag, Vec::new()));
        }
        self.last_tag = tag;
    }

    fn close(&mut self) {
        let (tag, children) = self.open.pop().expect("an element is open");
        let start = children.first().map_or(0, |node| node.span.start);
        let end = children.last().map_or(0, |node| node.span.end);
        let parent = self
            .open
            .last_mut()
            .map_or(&mut self.root, |(_, nodes)| nodes);
        parent.push(Node {
            kind: element(tag, &[], Some(children)),
            span: Span::new(start, end),
        });
    }

    fn push(&mut self, nodes: Vec<Node>) {
        let (_, children) = self.open.last_mut().expect("a line has a level");
        children.extend(nodes);
    }

    fn finish(mut self) -> Vec<Node> {
        while !self.open.is_empty() {
            self.close();
        }
        self.root
    }
}

// ── Patterns ───────────────────────────────────────────────────────────────

/// `\s` of JavaScript.
fn is_space(c: char) -> bool {
    c == '\n' || is_line_space(c) && c != '\u{180e}'
}

/// `Patterns.spaceNoTerminator`
fn is_line_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn trim_line_space(s: &str) -> &str {
    s.trim_start_matches(is_line_space)
}

fn trimmed_range(src: &str, text: Text) -> Expr {
    let content = &src[text.start..text.end];
    let start = text.end - content.trim_start_matches(is_space).len();
    let end = text.start + content.trim_end_matches(is_space).len();
    Expr::new(start, end.max(start))
}

fn starts_with_ignoring_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn find_ignoring_case(s: &str, what: &str) -> Option<usize> {
    s.as_bytes()
        .windows(what.len())
        .position(|bytes| bytes.eq_ignore_ascii_case(what.as_bytes()))
}

/// `[A-Za-z][\w-]*`, the name of a macro or a template.
fn template_name_len(s: &str) -> Option<usize> {
    s.starts_with(|c: char| c.is_ascii_alphabetic()).then(|| {
        s.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
            .unwrap_or(s.len())
    })
}

/// `Patterns.url`
fn url_len(s: &str) -> Option<usize> {
    const SCHEMES: &[&str] = &[
        "file:",
        "http:",
        "https:",
        "mailto:",
        "ftp:",
        "javascript:",
        "irc:",
        "news:",
        "data:",
    ];
    let scheme = SCHEMES.iter().find(|scheme| s.starts_with(*scheme))?;
    let len = s
        .find(|c: char| is_space(c) || matches!(c, '\'' | '"'))
        .unwrap_or(s.len());
    (len > scheme.len()).then_some(len)
}

/// `/*...*/`, `/%...%/` or `<!--...-->`. A comment that is not closed is as long as its
/// opening mark.
fn comment_len(s: &str) -> Option<usize> {
    let (open, close) = [("/*", "*/"), ("/%", "%/"), ("<!--", "-->")]
        .into_iter()
        .find(|(open, _)| s.starts_with(open))?;
    let content = &s[open.len()..];
    let len = content.find(close).map_or(0, |len| len + close.len());
    Some(open.len() + len)
}

/// `\[[<>]?[Ii][Mm][Gg]\[`
fn image_prefix_len(s: &str) -> Option<usize> {
    ["[img[", "[<img[", "[>img["]
        .into_iter()
        .find_map(|prefix| starts_with_ignoring_case(s, prefix).then_some(prefix.len()))
}

/// `<name\s*/?>`, in any case.
fn simple_tag_len(s: &str, name: &str) -> Option<usize> {
    if !starts_with_ignoring_case(s.strip_prefix('<')?, name) {
        return None;
    }
    let rest = s[1 + name.len()..].trim_start_matches(is_space);
    let rest = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('>')?;
    Some(s.len() - rest.len())
}

/// `</name\s*>`, in any case.
fn closing_tag_len(s: &str, name: &str) -> Option<usize> {
    let rest = s.strip_prefix("</")?;
    let found = rest.get(..name.len())?;
    if found.to_lowercase() != name {
        return None;
    }
    let rest = rest[name.len()..]
        .trim_start_matches(is_space)
        .strip_prefix('>')?;
    Some(s.len() - rest.len())
}

/// The start tag that the `htmlTag` parser matches. `custom_elements` is whether its name
/// is `Patterns.htmlTagName`, which has them, or `\w+`.
fn html_tag_len(s: &str, custom_elements: bool) -> Option<usize> {
    // `PCENChar` of the HTML standard, without `_`, `-`, `.` and what is alphanumeric.
    let is_element_char = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, '-' | '.' | '_' | '\u{b7}' | '\u{200c}' | '\u{200d}' | '\u{203f}'
                | '\u{2040}' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{37d}'
                | '\u{37f}'..='\u{1fff}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
                | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}'
                | '\u{10000}'..='\u{effff}')
    };
    let after = s.strip_prefix('<')?;
    let name = if custom_elements {
        after
            .starts_with(|c: char| c.is_ascii_alphabetic())
            .then_some(())?;
        let name = &after[..after.find(|c| !is_element_char(c)).unwrap_or(after.len())];
        if !name.contains('-') && !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        name
    } else {
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        &after[..after.find(|c| !is_word(c)).unwrap_or(after.len())]
    };
    if name.is_empty() {
        return None;
    }
    let mut rest = &after[name.len()..];
    loop {
        let unspaced = rest.trim_start_matches(is_space);
        let close = unspaced.strip_prefix('/').unwrap_or(unspaced);
        if let Some(rest) = close.strip_prefix('>') {
            return Some(s.len() - rest.len());
        }
        if unspaced.len() == rest.len() {
            return None;
        }
        // The attribute name, and `= value` if there is one.
        let name = unspaced.find(|c: char| {
            matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '"' | '\'' | '>' | '/' | '=')
                || is_space(c)
        })?;
        if name == 0 {
            return None;
        }
        rest = &unspaced[name..];
        let Some(value) = rest.trim_start_matches(is_space).strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start_matches(is_space);
        let len = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].find(quote)? + 2,
            _ => value
                .find(|c: char| matches!(c, '"' | '\'' | '=' | '<' | '>' | '`') || is_space(c))
                .unwrap_or(value.len()),
        };
        if len == 0 {
            return None;
        }
        rest = &value[len..];
    }
}

/// `Patterns.variable` and `.name`, `[number]`, `["name"]`, `['name']` or `[$name]` after it.
fn variable_len(s: &str) -> Option<usize> {
    fn identifier_len(s: &str) -> Option<usize> {
        let is_first = |c: char| c.is_ascii_alphabetic() || matches!(c, '$' | '_');
        s.starts_with(is_first).then(|| {
            s.find(|c: char| !is_first(c) && !c.is_ascii_digit())
                .unwrap_or(s.len())
        })
    }
    fn name_len(s: &str) -> Option<usize> {
        Some(1 + identifier_len(s.strip_prefix(['$', '_'])?)?)
    }
    fn index_len(s: &str) -> Option<usize> {
        let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            return Some(digits);
        }
        if let Some(len) = name_len(s) {
            return Some(len);
        }
        let quote = s.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let mut chars = s[1..].char_indices();
        while let Some((at, c)) = chars.next() {
            if c == '\\' {
                chars.next().filter(|&(_, c)| c != '\n')?;
            } else if c == quote {
                return (at > 0).then_some(at + 2);
            }
        }
        None
    }
    let mut len = name_len(s)?;
    loop {
        let rest = &s[len..];
        let property = rest
            .strip_prefix('.')
            .and_then(identifier_len)
            .map(|n| n + 1);
        let index = || {
            let index = rest.strip_prefix('[')?;
            let len = index_len(index)?;
            index[len..].starts_with(']').then_some(len + 2)
        };
        let Some(more) = property.or_else(index) else {
            return Some(len);
        };
        len += more;
    }
}

/// An item of `Patterns.inlineCss` and its length: the classes and ids of a `.a#b;` item,
/// each with its mark, and nothing for `name(value):` and `name:value;`.
fn inline_css_item(s: &str) -> Option<(usize, Option<Vec<&str>>)> {
    /// `Patterns.anyLetter`
    fn is_letter(c: char) -> bool {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '-' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
                | '\u{f8}'..='\u{ff}' | '\u{150}' | '\u{151}' | '\u{170}' | '\u{171}')
    }
    let name = s.trim_start_matches(is_letter);
    if name.len() < s.len() {
        if let Some(value) = name.strip_prefix('(') {
            let end = value.find([')', '|', '\n']);
            if let Some(rest) = end
                .filter(|&end| end > 0)
                .and_then(|end| value[end..].strip_prefix("):"))
            {
                return Some((s.len() - rest.len(), None));
            }
        }
    }
    let unspaced = trim_line_space(s);
    let name = unspaced.trim_start_matches(is_letter);
    if name.len() < unspaced.len() {
        let value = trim_line_space(name).strip_prefix(':')?;
        let end = value.find([';', '|', '\n']).filter(|&end| end > 0)?;
        let rest = value[end..].strip_prefix(';')?;
        return Some((s.len() - rest.len(), None));
    }
    let mut names = Vec::new();
    let mut rest = unspaced;
    while let Some(name) = rest.strip_prefix(['.', '#']) {
        let after = name.trim_start_matches(is_letter);
        if after.len() == name.len() {
            return None;
        }
        names.push(&rest[..rest.len() - after.len()]);
        rest = trim_line_space(after);
    }
    let rest = rest.strip_prefix(';').filter(|_| !names.is_empty())?;
    Some((s.len() - rest.len(), Some(names)))
}

fn block_context_after(tag: &str) -> BlockContext {
    if BLOCK_TAGS.contains(&tag) {
        BlockContext::Yes
    } else {
        BlockContext::No
    }
}

/// `slurpQuote`: the end of the string that `quote` opened before `pos`.
fn skip_quoted(bytes: &[u8], mut pos: usize, quote: u8) -> Option<usize> {
    loop {
        match *bytes.get(pos)? {
            b'\n' => return None,
            b'\\' => {
                pos += 1;
                if *bytes.get(pos)? == b'\n' {
                    return None;
                }
            }
            b if b == quote => return Some(pos + 1),
            _ => {}
        }
        pos += 1;
    }
}

/// Where the arguments of a macro that start at `start` end, which is at its `>>`.
///
/// The pattern takes, as often as it can, a comment (if `comments`), a string, `[[...]]`,
/// `[img[...]]` or one character that does not start a `>>`, and then needs a `>>`. When it
/// comes to the end without one, it goes back to the last part it can read another way: a
/// string as its characters, for example. What follows a position does not depend on how it
/// was reached, so a position is not tried twice.
fn macro_args_end(bytes: &[u8], start: usize, comments: bool) -> Option<usize> {
    let mut tried = vec![false; bytes.len() - start + 1];
    let mut untried = vec![start];
    let mut ways = Vec::new();
    while let Some(mut pos) = untried.pop() {
        while !std::mem::replace(&mut tried[pos - start], true) {
            if bytes[pos..].starts_with(b">>") {
                return Some(pos);
            }
            if pos == bytes.len() {
                break;
            }
            macro_arg_ends(bytes, pos, comments, &mut ways);
            ways.push(pos + 1);
            let first = ways.remove(0);
            untried.extend(ways.drain(..).rev());
            pos = first;
        }
    }
    None
}

/// Where the comment, string, link or image that starts at `pos` ends, in the order the
/// pattern tries them.
fn macro_arg_ends(bytes: &[u8], pos: usize, comments: bool, ends: &mut Vec<usize>) {
    let rest = &bytes[pos..];
    let find = |from: usize, what: &[u8]| {
        rest[from..]
            .windows(what.len())
            .position(|bytes| bytes == what)
            .map(|at| from + at)
    };
    match rest[0] {
        b'/' if comments && rest.starts_with(b"/*") => {
            ends.extend(find(2, b"*/").map(|at| pos + at + 2));
        }
        b'/' if comments && rest.starts_with(b"//") => {
            ends.extend(find(2, b"\n").map(|at| pos + at + 1));
        }
        quote @ (b'`' | b'"' | b'\'') => {
            let mut at = 1;
            while at < rest.len() {
                if rest[at] == quote {
                    ends.push(pos + at + 1);
                    return;
                }
                if rest[at] == b'\\' {
                    at += 1;
                    if rest.get(at) == Some(&b'\n') {
                        return;
                    }
                }
                at += 1;
            }
        }
        b'[' => {
            let open = if rest.starts_with(b"[[") {
                2
            } else {
                let prefix = std::str::from_utf8(&rest[..rest.len().min(6)]);
                let prefix = prefix.unwrap_or_else(|e| {
                    std::str::from_utf8(&rest[..e.valid_up_to()]).expect("valid up to there")
                });
                match image_prefix_len(prefix) {
                    Some(len) => len,
                    None => return,
                }
            };
            for at in open..rest.len() {
                if rest[at] == b'\n' {
                    return;
                }
                if rest[at..].starts_with(b"]]") {
                    let run = rest[at..].iter().take_while(|&&b| b == b']').count();
                    ends.extend((2..=run).rev().map(|n| pos + at + n));
                }
            }
        }
        _ => {}
    }
}

// ── Macro arguments ────────────────────────────────────────────────────────

/// The part of `args`, which starts at `base` in the source, that `part` is.
fn expr_of(args: &str, base: usize, part: &str) -> Expr {
    let start = base + (part.as_ptr() as usize - args.as_ptr() as usize);
    Expr::new(start, start + part.len())
}

/// Parse `<<for>>` arguments into the appropriate variant.
fn parse_for_args(args: &str, base: usize) -> MacroArgs {
    let trimmed = args.trim();
    // Check for C-style: contains `;`
    if trimmed.contains(';') {
        let mut parts = args.splitn(3, ';').map(|part| {
            let part = part.trim();
            (!part.is_empty()).then(|| Box::new(expr_of(args, base, part)))
        });
        return MacroArgs::ForCStyle {
            init: parts.next().flatten(),
            cond: parts.next().flatten(),
            update: parts.next().flatten(),
        };
    }
    // `_value range collection` or `_key, _value range collection`
    let Some((before, collection)) = trimmed.split_once(" range ") else {
        return MacroArgs::Expr(make_trimmed_expr(args, base));
    };
    let mut vars = before.splitn(2, ',').map(|var| var.trim().to_string());
    MacroArgs::ForIn {
        value_var: vars.next().unwrap_or_default(),
        key_var: vars.next(),
        collection: Box::new(expr_of(args, base, collection.trim())),
    }
}

/// Parse link macro args: `<<link "text" "passage">>` or `<<link [[text|passage]]>>`.
fn parse_link_macro_args(args: &str, base: usize) -> MacroArgs {
    if args.starts_with("[[") {
        let trimmed = args.trim();
        let Some(inner) = trimmed
            .strip_prefix("[[")
            .and_then(|s| s.strip_suffix("]]"))
        else {
            return MacroArgs::Raw(args.to_string());
        };
        let (text, passage) = match inner.split_once('|') {
            Some((text, passage)) => (text, Some(passage)),
            None => (inner, None),
        };
        return MacroArgs::LinkArgs {
            text: LinkText::Plain(text.to_string()),
            passage: passage.map(|passage| {
                if passage.starts_with(['$', '_']) {
                    LinkTarget::Expr(Box::new(expr_of(args, base, passage)))
                } else {
                    LinkTarget::Name(passage.to_string())
                }
            }),
        };
    }
    let mut values = split_link_args(args, base).into_iter();
    let Some(text_expr) = values.next() else {
        return MacroArgs::None;
    };
    let text = &args[text_expr.start - base..text_expr.end - base];
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote));
    MacroArgs::LinkArgs {
        text: match quoted {
            Some(text) => LinkText::Plain(text.to_string()),
            None => LinkText::Expr(Box::new(text_expr)),
        },
        passage: values
            .next()
            .map(|passage| LinkTarget::Expr(Box::new(passage))),
    }
}

/// Parse the arguments of a macro that takes a passage: `[[...]]` link markup or an
/// expression.
fn parse_navigation_args(args: &str, base: usize) -> MacroArgs {
    if !args.starts_with("[[") {
        return MacroArgs::Expr(make_trimmed_expr(args, base));
    }
    let trimmed = args.trim();
    let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
    else {
        return MacroArgs::Raw(args.to_string());
    };
    let passage = if let Some((_, passage)) = inner.rsplit_once('|') {
        passage
    } else if let Some((_, passage)) = inner.split_once("->") {
        passage
    } else if let Some((passage, _)) = inner.split_once("<-") {
        passage
    } else {
        inner
    }
    .trim();
    if passage.starts_with(['$', '_']) {
        MacroArgs::Expr(expr_of(args, base, passage))
    } else {
        MacroArgs::Raw(passage.to_string())
    }
}

// ── Expression splitting helpers ──────────────────────────────────────────

/// Create a trimmed Expr from a source slice with a base offset.
fn make_trimmed_expr(src: &str, base: usize) -> Expr {
    let trimmed = src.trim();
    let offset = base + (trimmed.as_ptr() as usize - src.as_ptr() as usize);
    Expr::new(offset, offset + trimmed.len())
}

/// Split a comma-separated assignment list into individual Expr spans.
/// Respects bracket/paren/string depth — commas inside nested expressions
/// are not treated as separators.
fn split_assignment_list(src: &str, base: usize) -> Vec<Expr> {
    let mut result = Vec::new();
    let bytes = src.as_bytes();
    let mut start = 0;
    let mut depth = 0i32;
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth -= 1;
                i += 1;
            }
            b'"' | b'\'' => {
                i = skip_string_in(bytes, i);
            }
            b'`' => {
                i = skip_template_in(bytes, i);
            }
            b',' if depth == 0 => {
                let piece = src[start..i].trim();
                if !piece.is_empty() {
                    let offset = base + (piece.as_ptr() as usize - src.as_ptr() as usize);
                    result.push(Expr::new(offset, offset + piece.len()));
                }
                start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }

    // Last piece
    let piece = src[start..].trim();
    if !piece.is_empty() {
        let offset = base + (piece.as_ptr() as usize - src.as_ptr() as usize);
        result.push(Expr::new(offset, offset + piece.len()));
    }

    result
}

/// Split `<<case val1 val2>>` values on whitespace at depth 0.
///
/// Classifies each token per SugarCube's `parseArgs()` tokenizer — case values are NOT
/// TwineScript expressions. Keywords (`lte`, `is`, etc.) are barewords here.
fn split_case_values(src: &str, base: usize) -> Vec<CaseArg> {
    let mut result = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Skip whitespace
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        // Scan one token
        let val_start = i;
        let mut depth = 0i32;
        while i < bytes.len() {
            match bytes[i] {
                b'(' | b'[' | b'{' => {
                    depth += 1;
                    i += 1;
                }
                b')' | b']' | b'}' => {
                    depth -= 1;
                    i += 1;
                }
                b'"' | b'\'' => {
                    i = skip_string_in(bytes, i);
                }
                b'`' => {
                    i = skip_template_in(bytes, i);
                }
                b' ' | b'\t' | b'\n' if depth == 0 => break,
                _ => i += 1,
            }
        }

        if i > val_start {
            // Strip trailing comma — SugarCube's parseArgs silently ignores them
            // and some authors write `<<case "a", "b">>` with commas.
            let mut end = i;
            while end > val_start && bytes[end - 1] == b',' {
                end -= 1;
            }
            if end > val_start {
                let token = src[val_start..end].trim();
                let arg = classify_case_token(token, base + val_start, base + end);
                result.push(arg);
            }
        }
    }

    result
}

/// Classify a single case value token per SugarCube's `parseArgs()` logic.
fn classify_case_token(token: &str, start: usize, end: usize) -> CaseArg {
    if token.is_empty() {
        return CaseArg::Null;
    }
    let b = token.as_bytes();
    // Variable reference: $name or _name
    if (b[0] == b'$' || b[0] == b'_') && token.len() > 1 && b[1].is_ascii_alphanumeric() {
        return CaseArg::Variable(Expr::new(start, end));
    }
    // Backtick expression: `expr`
    if b[0] == b'`' && b[b.len() - 1] == b'`' && token.len() >= 2 {
        return CaseArg::BacktickExpr(Expr::new(start + 1, end - 1));
    }
    // Quoted string: "text" or 'text'
    if (b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'') {
        return CaseArg::StringLit(Expr::new(start, end));
    }
    // Keyword literals
    match token {
        "null" => return CaseArg::Null,
        "undefined" => return CaseArg::Undefined,
        "true" => return CaseArg::True,
        "false" => return CaseArg::False,
        "NaN" => return CaseArg::Nan,
        _ => {}
    }
    // settings.x / setup.x property access → evalTwineScript (not a string constant)
    if token.starts_with("settings.")
        || token.starts_with("settings[")
        || token.starts_with("setup.")
        || token.starts_with("setup[")
    {
        return CaseArg::Variable(Expr::new(start, end));
    }
    // [[...]] link markup in arg position
    if token.starts_with("[[") && token.ends_with("]]") {
        return CaseArg::SquareBracket(token.to_string());
    }
    // Numeric literal
    if let Ok(n) = token.parse::<f64>() {
        return CaseArg::Number(n);
    }
    // Anything else: bareword — NOT desugared (not a TwineScript operator here)
    CaseArg::Bareword(token.to_string())
}

/// Split link macro arguments into individual expression spans.
/// Handles: <<link "text">> and <<link "text" "passage">>
/// Splits on whitespace at depth 0, treating quoted strings as single tokens.
fn split_link_args(src: &str, base: usize) -> Vec<Expr> {
    let bytes = src.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val_start = i;
        let mut depth = 0i32;
        while i < bytes.len() {
            match bytes[i] {
                b'(' | b'[' | b'{' => {
                    depth += 1;
                    i += 1;
                }
                b')' | b']' | b'}' => {
                    depth -= 1;
                    i += 1;
                }
                b'"' | b'\'' => {
                    i = skip_string_in(bytes, i);
                }
                b'`' => {
                    i = skip_template_in(bytes, i);
                }
                b' ' | b'\t' | b'\n' if depth == 0 => break,
                _ => i += 1,
            }
        }
        if i > val_start {
            result.push(Expr::new(base + val_start, base + i));
        }
    }
    result
}

/// Skip a string literal starting at position `i`, returning the position after.
fn skip_string_in(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            return i + 1;
        }
        if bytes[i] == b'\\' {
            i += 1;
        }
        i += 1;
    }
    i
}

/// Skip a template literal starting at position `i`, returning the position after.
fn skip_template_in(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            return i + 1;
        }
        if bytes[i] == b'\\' {
            i += 1;
        }
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(src: &str) -> PassageAst {
        parse(src, Dialect::of_version("2.36.1"))
    }

    fn first_node(src: &str) -> Node {
        let ast = parse_str(src);
        ast.body
            .into_iter()
            .next()
            .expect("expected at least one node")
    }

    // ── Plain text ──────────────────────────────────────────────────

    #[test]
    fn plain_text() {
        let ast = parse_str("Hello world!");
        assert_eq!(ast.body.len(), 1);
        assert!(matches!(&ast.body[0].kind, NodeKind::Text(s) if s == "Hello world!"));
        assert!(ast.errors.is_empty());
    }

    // ── Variable interpolation ──────────────────────────────────────

    #[test]
    fn story_var_interpolation() {
        let ast = parse_str("Hello $name!");
        assert_eq!(ast.body.len(), 3);
        assert!(matches!(&ast.body[0].kind, NodeKind::Text(s) if s == "Hello "));
        assert!(matches!(&ast.body[1].kind, NodeKind::VarInterp(_)));
        assert!(matches!(&ast.body[2].kind, NodeKind::Text(s) if s == "!"));
    }

    #[test]
    fn temp_var_interpolation() {
        let ast = parse_str("Value: _temp done");
        assert_eq!(ast.body.len(), 3);
        assert!(matches!(&ast.body[0].kind, NodeKind::Text(s) if s == "Value: "));
        assert!(matches!(&ast.body[1].kind, NodeKind::VarInterp(_)));
    }

    #[test]
    fn chained_var_interpolation() {
        let ast = parse_str("$obj.prop.sub");
        let node = &ast.body[0];
        if let NodeKind::VarInterp(e) = &node.kind {
            assert_eq!(e.text(&ast.source), "$obj.prop.sub");
        } else {
            panic!("expected VarInterp");
        }
    }

    // ── Links ───────────────────────────────────────────────────────

    #[test]
    fn simple_link() {
        let node = first_node("[[Kitchen]]");
        if let NodeKind::Link(link) = &node.kind {
            assert!(matches!(&link.text, LinkText::Plain(s) if s == "Kitchen"));
            assert!(matches!(&link.target, LinkTarget::Name(s) if s == "Kitchen"));
        } else {
            panic!("expected Link");
        }
    }

    #[test]
    fn link_with_text() {
        let node = first_node("[[Leave|Lobby]]");
        if let NodeKind::Link(link) = &node.kind {
            assert!(matches!(&link.text, LinkText::Plain(s) if s == "Leave"));
            assert!(matches!(&link.target, LinkTarget::Name(s) if s == "Lobby"));
        } else {
            panic!("expected Link");
        }
    }

    #[test]
    fn link_with_variable_target() {
        let node = first_node("[[Back|$prevRoom]]");
        if let NodeKind::Link(link) = &node.kind {
            assert!(matches!(&link.text, LinkText::Plain(s) if s == "Back"));
            assert!(matches!(&link.target, LinkTarget::Expr(_)));
        } else {
            panic!("expected Link");
        }
    }

    #[test]
    fn link_with_arrow() {
        let node = first_node("[[Go back->Foyer]]");
        if let NodeKind::Link(link) = &node.kind {
            assert!(matches!(&link.text, LinkText::Plain(s) if s == "Go back"));
            assert!(matches!(&link.target, LinkTarget::Name(s) if s == "Foyer"));
        } else {
            panic!("expected Link");
        }
    }

    // ── Images ──────────────────────────────────────────────────────

    #[test]
    fn image_simple() {
        let node = first_node("[img[photo.png]]");
        if let NodeKind::Image { src, link } = &node.kind {
            assert_eq!(src, "photo.png");
            assert!(link.is_none());
        } else {
            panic!("expected Image, got {:?}", node.kind);
        }
    }

    #[test]
    fn image_with_link() {
        let node = first_node("[img[photo.png][https://example.com]]");
        if let NodeKind::Image { src, link } = &node.kind {
            assert_eq!(src, "photo.png");
            assert_eq!(link.as_deref(), Some("https://example.com"));
        } else {
            panic!("expected Image, got {:?}", node.kind);
        }
    }

    #[test]
    fn image_in_text() {
        let ast = parse_str("before[img[pic.jpg]]after");
        assert_eq!(ast.body.len(), 3);
        assert!(matches!(&ast.body[0].kind, NodeKind::Text(s) if s == "before"));
        assert!(matches!(&ast.body[1].kind, NodeKind::Image { src, .. } if src == "pic.jpg"));
        assert!(matches!(&ast.body[2].kind, NodeKind::Text(s) if s == "after"));
    }

    // ── Link setters ──────────────────────────────────────────────────

    #[test]
    fn link_with_setter() {
        let ast = parse_str("[[text|passage][$x to 5]]");
        let NodeKind::Link(link) = &ast.body[0].kind else {
            panic!("expected Link");
        };
        assert!(matches!(&link.text, LinkText::Plain(s) if s == "text"));
        assert!(matches!(&link.target, LinkTarget::Name(s) if s == "passage"));
        let setter = link.setter.as_ref().unwrap();
        assert_eq!(setter.text(&ast.source), "$x to 5");
    }

    /// SugarCube shows malformed markup as text.
    #[test]
    fn link_with_multiple_setters_is_text() {
        let ast = parse_str("[[Go|Room][1][2]]");
        assert!(
            matches!(&ast.body[..], [Node { kind: NodeKind::Text(s), .. }]
            if s == "[[Go|Room][1][2]]")
        );
    }

    // ── Self-closing macros ─────────────────────────────────────────

    #[test]
    fn set_macro() {
        let node = first_node("<<set $x to 5>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "set");
            assert!(matches!(m.args, MacroArgs::AssignList(_)));
            assert!(m.clauses.is_empty());
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn set_multi_assign() {
        let node = first_node("<<set $x to 1, $y to 2>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "set");
            if let MacroArgs::AssignList(list) = &m.args {
                assert_eq!(list.len(), 2);
            } else {
                panic!("expected AssignList");
            }
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn print_macro() {
        let node = first_node("<<print $x + 1>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "print");
            assert!(matches!(m.args, MacroArgs::Expr(_)));
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn print_shorthand() {
        let node = first_node("<<= $x>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "=");
            assert!(matches!(m.args, MacroArgs::Expr(_)));
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn run_macro() {
        let node = first_node("<<run $arr.push(5)>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "run");
            assert!(matches!(m.args, MacroArgs::Expr(_)));
        } else {
            panic!("expected Macro");
        }
    }

    // ── Block macros ────────────────────────────────────────────────

    #[test]
    fn if_block() {
        let node = first_node("<<if $x is 1>>yes<</if>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            assert_eq!(m.clauses.len(), 1);
            assert_eq!(m.clauses[0].kind, "if");
            assert_eq!(m.clauses[0].body.len(), 1);
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn if_else_block() {
        let node = first_node("<<if $x>>yes<<else>>no<</if>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            assert_eq!(m.clauses.len(), 2);
            assert_eq!(m.clauses[0].kind, "if");
            assert_eq!(m.clauses[1].kind, "else");
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn if_elseif_else_block() {
        let node = first_node("<<if $x>>a<<elseif $y>>b<<else>>c<</if>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            assert_eq!(m.clauses.len(), 3);
            assert_eq!(m.clauses[0].kind, "if");
            assert_eq!(m.clauses[1].kind, "elseif");
            assert_eq!(m.clauses[2].kind, "else");
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn switch_block() {
        let src = r#"<<switch $x>><<case 1>>one<<case 2>>two<<default>>other<</switch>>"#;
        let node = first_node(src);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "switch");
            assert_eq!(m.clauses.len(), 4);
            assert_eq!(m.clauses[0].kind, "switch");
            assert_eq!(m.clauses[1].kind, "case");
            assert_eq!(m.clauses[2].kind, "case");
            assert_eq!(m.clauses[3].kind, "default");
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn for_c_style() {
        let node = first_node("<<for _i to 0; _i lt 10; _i++>>body<</for>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "for");
            assert_eq!(m.clauses.len(), 1);
            if let MacroArgs::ForCStyle { init, cond, update } = &m.clauses[0].args {
                assert!(init.is_some());
                assert!(cond.is_some());
                assert!(update.is_some());
            } else {
                panic!("expected ForCStyle, got {:?}", m.clauses[0].args);
            }
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn for_range() {
        let node = first_node("<<for _item range $array>>body<</for>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "for");
            if let MacroArgs::ForIn { value_var, .. } = &m.clauses[0].args {
                assert_eq!(value_var, "_item");
            } else {
                panic!("expected ForIn");
            }
        } else {
            panic!("expected Macro");
        }
    }

    // ── Special macros ──────────────────────────────────────────────

    #[test]
    fn silently_block() {
        let node = first_node("<<silently>><<set $x to 1>><</silently>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "silently");
            assert_eq!(m.clauses.len(), 1);
            assert!(!m.clauses[0].body.is_empty());
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn widget_definition() {
        let node = first_node(r#"<<widget "myWidget">>body<</widget>>"#);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "widget");
            assert_eq!(m.clauses.len(), 1);
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn script_raw_block() {
        let node = first_node("<<script>>var x = 1 + 2;<</script>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "script");
            // Raw body should be preserved
            if let MacroArgs::Raw(body) = &m.clauses[0].args {
                assert_eq!(body, "var x = 1 + 2;");
            } else {
                panic!("expected Raw args");
            }
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn link_macro_with_text() {
        let node = first_node(r#"<<link "Click me">>body<</link>>"#);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "link");
            assert_eq!(m.clauses.len(), 1);
        } else {
            panic!("expected Macro");
        }
    }

    // ── Custom/unknown macros ───────────────────────────────────────

    #[test]
    fn unknown_block_macro_is_an_orphaned_close() {
        let ast = parse_str("<<myWidget>>content<</myWidget>>");
        assert!(
            ast.errors
                .iter()
                .any(|e| e.to_string().contains("orphaned closing tag")),
            "{:?}",
            ast.errors
        );
    }

    #[test]
    fn unknown_self_closing_macro() {
        let node = first_node("<<customEffect>>");
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "customEffect");
            assert!(m.clauses.is_empty());
        } else {
            panic!("expected Macro");
        }
    }

    // ── HTML ────────────────────────────────────────────────────────

    #[test]
    fn inline_html() {
        let node = first_node("<span class=\"red\">text</span>");
        let NodeKind::Element {
            tag,
            attrs,
            children: Some(children),
            ..
        } = &node.kind
        else {
            panic!("expected Element, got {:?}", node.kind);
        };
        assert_eq!(tag, "span");
        assert_eq!(attrs[..], [("class".to_string(), "red".to_string())]);
        assert!(matches!(&children[..], [Node { kind: NodeKind::Text(s), .. }] if s == "text"));
    }

    #[test]
    fn br_tag() {
        assert!(matches!(first_node("<br>").kind, NodeKind::LineBreak));
    }

    // ── Nested structures ───────────────────────────────────────────

    #[test]
    fn nested_if() {
        let src = "<<if $a>><<if $b>>inner<</if>><</if>>";
        let node = first_node(src);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            assert_eq!(m.clauses.len(), 1);
            // Inner should contain a nested if macro
            let inner_nodes = &m.clauses[0].body;
            assert!(inner_nodes
                .iter()
                .any(|n| matches!(&n.kind, NodeKind::Macro(m) if m.name == "if")));
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn link_inside_if() {
        let src = "<<if $x>>[[Go|Lobby]]<</if>>";
        let node = first_node(src);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            let body = &m.clauses[0].body;
            assert!(body.iter().any(|n| matches!(&n.kind, NodeKind::Link(_))));
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn macro_inside_link_macro() {
        let src = "<<link [[Leave|Menu]]>><<set $x to 1>><</link>>";
        let node = first_node(src);
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "link");
            let body = &m.clauses[0].body;
            assert!(body
                .iter()
                .any(|n| matches!(&n.kind, NodeKind::Macro(inner) if inner.name == "set")));
        } else {
            panic!("expected Macro");
        }
    }

    // ── Error recovery ──────────────────────────────────────────────

    #[test]
    fn unclosed_macro_doesnt_panic() {
        let ast = parse_str("<<if $x>>content");
        assert!(!ast.errors.is_empty());
        assert!(!ast.body.is_empty());
    }

    #[test]
    fn orphaned_close_doesnt_panic() {
        let ast = parse_str("text<</if>>");
        assert!(!ast.errors.is_empty());
    }

    #[test]
    fn close_tag_name_mismatch() {
        // <<for>> closed by <</if>> — the for should report unclosed,
        // and the <</if>> should become an orphaned close error.
        let ast = parse_str("<<for _i to 0; _i lt 3; _i++>>body<</if>>");
        assert!(!ast.errors.is_empty());
        let msgs: Vec<&str> = ast.errors.iter().map(|e| e.message.as_str()).collect();
        assert!(
            msgs.iter().any(|m| m.contains("unclosed")),
            "expected 'unclosed' error, got: {msgs:?}"
        );
    }

    #[test]
    fn link_with_apostrophe_in_macro_args() {
        // Apostrophe in passage name inside [[...]] must not be treated as string delimiter
        let src = r#"<<link [[Bob's House|BobsHouse]]>><<set $x to 1>><</link>>"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        let node = &ast.body[0];
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "link");
        } else {
            panic!("expected Macro");
        }
    }

    #[test]
    fn triple_angle_bracket_as_text() {
        // <<< should be treated as literal text, not cause errors
        let ast = parse_str("before<<<after");
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
    }

    #[test]
    fn radiobutton_is_self_closing() {
        // radiobutton should not consume following content as body
        let src = r#"<<if $x>><<radiobutton "$choice" 1>> Option 1<</if>>"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        let node = &ast.body[0];
        if let NodeKind::Macro(m) = &node.kind {
            assert_eq!(m.name, "if");
            assert_eq!(m.clauses.len(), 1);
        } else {
            panic!("expected if macro");
        }
    }

    #[test]
    fn radiobutton_args_parsed_as_case_values() {
        // <<radiobutton "$var" "brown" checked>> should produce 3 separate tokens,
        // not one packed raw string.
        let src = r#"<<radiobutton "$hairColour" "brown" checked>>"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        assert_eq!(ast.body.len(), 1);
        if let NodeKind::Macro(m) = &ast.body[0].kind {
            assert_eq!(m.name, "radiobutton");
            if let MacroArgs::CaseValues(args) = &m.args {
                assert_eq!(args.len(), 3, "expected 3 args, got {}", args.len());
                assert!(
                    matches!(&args[0], CaseArg::StringLit(_)),
                    "arg[0] should be StringLit, got {:?}",
                    args[0]
                );
                assert!(
                    matches!(&args[1], CaseArg::StringLit(_)),
                    "arg[1] should be StringLit, got {:?}",
                    args[1]
                );
                assert!(
                    matches!(&args[2], CaseArg::Bareword(s) if s == "checked"),
                    "arg[2] should be Bareword(\"checked\"), got {:?}",
                    args[2]
                );
            } else {
                panic!("expected CaseValues, got {:?}", m.args);
            }
        } else {
            panic!("expected Macro node");
        }
    }

    #[test]
    fn checkbox_args_parsed_as_case_values() {
        // <<checkbox "$var" "off" "on">> should produce 3 separate tokens.
        let src = r#"<<checkbox "$lights" "off" "on">>"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        if let NodeKind::Macro(m) = &ast.body[0].kind {
            assert_eq!(m.name, "checkbox");
            if let MacroArgs::CaseValues(args) = &m.args {
                assert_eq!(args.len(), 3, "expected 3 args, got {}", args.len());
            } else {
                panic!("expected CaseValues, got {:?}", m.args);
            }
        } else {
            panic!("expected Macro node");
        }
    }

    #[test]
    fn textbox_args_parsed_as_case_values() {
        // <<textbox "$var" "default" "PassageName">> should produce 3 separate tokens.
        let src = r#"<<textbox "$name" "Alice" "NextPassage">>"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        if let NodeKind::Macro(m) = &ast.body[0].kind {
            assert_eq!(m.name, "textbox");
            if let MacroArgs::CaseValues(args) = &m.args {
                assert_eq!(args.len(), 3, "expected 3 args, got {}", args.len());
            } else {
                panic!("expected CaseValues, got {:?}", m.args);
            }
        } else {
            panic!("expected Macro node");
        }
    }

    // ── Mixed content ───────────────────────────────────────────────

    #[test]
    fn mixed_content() {
        let src = "Hello $name! <<if $x is 1>><span class=\"blue\">yes</span><<else>>no<</if>> [[Back|Menu]]";
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        // Should have: Text, VarInterp, Text, Macro(if), Text, Link
        assert!(ast.body.len() >= 4);
    }

    #[test]
    fn complex_passage() {
        let src = r#"<<set $score to 0>><<set $room to "lobby">>

<<if $config.debug is 1>>
	<img class="icon" src="img/debug.png">
<</if>>

[[Kitchen]]
[[Attic]]"#;
        let ast = parse_str(src);
        assert!(ast.errors.is_empty(), "errors: {:?}", ast.errors);
        // Should parse without errors
        let macro_count = ast
            .body
            .iter()
            .filter(|n| matches!(n.kind, NodeKind::Macro(_)))
            .count();
        assert!(
            macro_count >= 3,
            "expected at least 3 macros, got {}",
            macro_count
        );
    }

    // ── Navigation macro [[...]] link syntax ─────────────────────────

    fn extract_macro_args(src: &str) -> MacroArgs {
        let ast = parse_str(src);
        let node = ast.body.into_iter().next().expect("expected node");
        match node.kind {
            NodeKind::Macro(m) => m.args,
            other => panic!("expected macro, got {:?}", other),
        }
    }

    #[test]
    fn back_link_pipe_variable() {
        // <<back [[game|$return]]>> → Expr pointing to "$return"
        let src = "<<back [[game|$return]]>>";
        let ast = parse_str(src);
        let node = ast.body.into_iter().next().unwrap();
        if let NodeKind::Macro(m) = node.kind {
            if let MacroArgs::Expr(e) = &m.args {
                assert_eq!(e.text(&ast.source), "$return");
            } else {
                panic!("expected Expr, got {:?}", m.args);
            }
        } else {
            panic!("expected macro");
        }
    }

    #[test]
    fn goto_link_bare_passage() {
        // <<goto [[Room]]>> → Raw("Room") since it's a literal passage name
        let args = extract_macro_args("<<goto [[Room]]>>");
        match args {
            MacroArgs::Raw(s) => {
                assert_eq!(s, "Room");
            }
            other => panic!("expected Raw, got {:?}", other),
        }
    }

    #[test]
    fn include_link_arrow_right() {
        // <<include [[text->Target]]>> → Raw("Target")
        let args = extract_macro_args("<<include [[text->Target]]>>");
        match args {
            MacroArgs::Raw(s) => {
                assert_eq!(s, "Target");
            }
            other => panic!("expected Raw, got {:?}", other),
        }
    }

    #[test]
    fn return_link_arrow_left() {
        // <<return [[Target<-text]]>> → Raw("Target")
        let args = extract_macro_args("<<return [[Target<-text]]>>");
        match args {
            MacroArgs::Raw(s) => {
                assert_eq!(s, "Target");
            }
            other => panic!("expected Raw, got {:?}", other),
        }
    }

    #[test]
    fn back_link_temp_variable() {
        // <<back [[game|_dest]]>> → Expr pointing to "_dest"
        let src = "<<back [[game|_dest]]>>";
        let ast = parse_str(src);
        let node = ast.body.into_iter().next().unwrap();
        if let NodeKind::Macro(m) = node.kind {
            if let MacroArgs::Expr(e) = &m.args {
                assert_eq!(e.text(&ast.source), "_dest");
            } else {
                panic!("expected Expr, got {:?}", m.args);
            }
        } else {
            panic!("expected macro");
        }
    }

    #[test]
    fn back_quoted_string_still_works() {
        // <<back "Lobby">> → Expr pointing to `"Lobby"`
        let src = r#"<<back "Lobby">>"#;
        let ast = parse_str(src);
        let node = ast.body.into_iter().next().unwrap();
        if let NodeKind::Macro(m) = node.kind {
            if let MacroArgs::Expr(e) = &m.args {
                assert_eq!(e.text(&ast.source), "\"Lobby\"");
            } else {
                panic!("expected Expr, got {:?}", m.args);
            }
        } else {
            panic!("expected macro");
        }
    }

    #[test]
    fn goto_no_args() {
        // <<goto>> → None (should not panic)
        let args = extract_macro_args("<<goto>>");
        assert!(matches!(args, MacroArgs::None));
    }
}
