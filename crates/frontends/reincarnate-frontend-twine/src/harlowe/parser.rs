//! Parser for Harlowe passage content.
//!
//! `markup` finds the tokens and `html` what they show; this attaches hooks to the macros
//! before them, as Harlowe does when it runs a passage (`section`), and reads the arguments
//! of macros.

use std::collections::VecDeque;

use super::ast::*;
use super::expr;
use super::html::{self, HookSource, Shown};
use super::lexer::ExprLexer;
use super::macros;
use super::markup::{self, Dialect, Kind, Token};
use super::translate::is_js_whitespace;
use super::FormatVersion;

/// Parse a passage of a story made with `version` of Harlowe into an AST.
pub fn parse(source: &str, version: FormatVersion) -> PassageAst {
    let body = in_every_dialect(version, |dialect| {
        let parser = Parser {
            source,
            dialect,
            span: None,
        };
        parser.markup(Span::new(0, source.len()))
    });
    PassageAst {
        body: body.unwrap_or_else(|reason| vec![unsupported(reason)]),
    }
}

/// Read a link with the given text and name of a passage, which is the text if the source
/// has none.
pub fn parse_link(
    text: &str,
    passage: Option<&str>,
    span: Span,
    version: FormatVersion,
) -> Result<LinkNode, String> {
    in_every_dialect(version, |dialect| link(text, passage, span, dialect))
}

/// What `parse` gives in the dialect of `version`, or the reason why it is not known.
fn in_every_dialect<T: std::fmt::Debug>(
    version: FormatVersion,
    parse: impl Fn(Dialect) -> T,
) -> Result<T, String> {
    let mut results = Dialect::of_version(version).into_iter().map(parse);
    let first = results
        .next()
        .ok_or("markup of a Harlowe version before 3.0.2 or after 3.3.9")?;
    if results.any(|other| format!("{other:?}") != format!("{first:?}")) {
        return Err(
            "markup that the known Harlowe versions before and after the one of the story read \
             differently"
                .to_string(),
        );
    }
    Ok(first)
}

fn unsupported(reason: String) -> Node {
    Node {
        kind: NodeKind::Unsupported(reason),
        span: Span::new(0, 0),
    }
}

/// Harlowe's `unescape`.
fn unescape(text: &str) -> String {
    text.replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&zwnj;", "\u{200c}")
        .replace("&amp;", "&")
}

/// The text of what is shown, or `None` if it is not known before the story runs.
fn text_of(shown: &[Shown]) -> Option<String> {
    let mut all = String::new();
    for item in shown {
        match item {
            Shown::Text(text) => all += text,
            // The whitespace in it is changed.
            Shown::Element { tag, .. } if tag == "tw-collapsed" => return None,
            Shown::Element { children, .. } => all += &text_of(children)?,
            Shown::Expression(_) | Shown::Hook { .. } | Shown::Unsupported(_) => return None,
        }
    }
    Some(all)
}

fn link(text: &str, passage: Option<&str>, span: Span, dialect: Dialect) -> LinkNode {
    // An empty name counts as none.
    let passage = passage.filter(|name| !name.is_empty()).unwrap_or(text);
    let name = unescape(passage);
    let tokens = markup::lex(&name, Span::new(0, name.len()), dialect);
    let evaluated = html::show(&name, &tokens, dialect);
    // Harlowe shows the text in a `tw-link` or `tw-broken-link`, and lexes it with the tag.
    let content = |tag: &str| {
        let source = format!("{tag}{text}</x-link>");
        let parser = Parser {
            source: &source,
            dialect,
            span: Some(span),
        };
        let mut nodes = parser.markup(Span::new(0, source.len()));
        let is_one = nodes.len() == 1;
        match nodes.pop().map(|node| node.kind) {
            Some(NodeKind::Element { tag, children, .. }) if is_one && tag == "x-link" => {
                Some(children)
            }
            _ => None,
        }
    };
    // Harlowe 3.0 has a mistake in the tag of links that are not broken.
    let is_same_if_broken = !dialect.is_3_0
        || format!("{:?}", content("<x-link \">")) == format!("{:?}", content("<x-link>"));
    let content = content("<x-link>")
        .filter(|_| is_same_if_broken)
        .unwrap_or_else(|| {
            vec![unsupported(format!(
                "link text `{text}`, whose markup does not end in the link"
            ))]
        });
    LinkNode {
        content,
        passage: text_of(&evaluated),
        own_name: (!dialect.is_3_0 && passage == text).then(|| text.to_string()),
        has_elements: evaluated
            .iter()
            .any(|item| matches!(item, Shown::Element { .. })),
    }
}

struct Parser<'a> {
    source: &'a str,
    dialect: Dialect,
    /// Where in the passage `source` is from, if it is not the passage.
    span: Option<Span>,
}

impl Parser<'_> {
    fn text(&self, span: Span) -> &str {
        &self.source[span.start..span.end]
    }

    fn markup(&self, span: Span) -> Vec<Node> {
        let tokens = markup::lex(self.source, span, self.dialect);
        self.nodes(html::show(self.source, &tokens, self.dialect))
    }

    fn nodes(&self, shown: Vec<Shown>) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut shown = VecDeque::from(shown);
        while let Some(item) = shown.pop_front() {
            let (kind, span) = match item {
                Shown::Expression(token) => {
                    let span = self.span.unwrap_or(token.span);
                    (self.expression(&token, span, &mut shown), span)
                }
                item => (self.shown(item), Span::new(0, 0)),
            };
            nodes.push(Node { kind, span });
        }
        nodes
    }

    /// The node of something that does not depend on what comes after it.
    fn shown(&self, item: Shown) -> NodeKind {
        match item {
            Shown::Text(text) => NodeKind::Text(text),
            Shown::Element {
                tag,
                attrs,
                children,
            } => NodeKind::Element {
                tag,
                attrs,
                children: self.nodes(children),
            },
            Shown::Hook {
                name,
                hidden,
                source,
            } => NodeKind::Hook(Hook {
                name,
                hidden,
                is_apart: false,
                body: match source {
                    HookSource::Markup(span) => self.markup(span),
                    HookSource::Tokens(tokens) => {
                        self.nodes(html::show(self.source, &tokens, self.dialect))
                    }
                },
            }),
            Shown::Unsupported(reason) => NodeKind::Unsupported(reason),
            Shown::Expression(token) => {
                NodeKind::Unsupported(format!("`{}` where it is", self.text(token.span)))
            }
        }
    }

    /// Take the hook that is next but for whitespace and line breaks, and those with it.
    fn take_hook(&self, shown: &mut VecDeque<Shown>) -> Option<Hook> {
        let gap = gap_length(shown);
        if !matches!(shown.get(gap), Some(Shown::Hook { .. })) {
            return None;
        }
        shown.drain(..gap);
        match self.shown(shown.pop_front()?) {
            NodeKind::Hook(hook) => Some(Hook {
                is_apart: gap > 0,
                ..hook
            }),
            _ => None,
        }
    }

    fn expression(&self, token: &Token, span: Span, next: &mut VecDeque<Shown>) -> NodeKind {
        match &token.kind {
            Kind::Link { text, passage } => {
                let (text, passage) = (self.text(*text), self.text(*passage));
                NodeKind::Link(link(text, Some(passage), span, self.dialect))
            }
            Kind::Macro { name } => self.macro_call(token, name, span, next),
            _ => {
                let name = self.text(token.span).to_string();
                match self.take_hook(next) {
                    Some(hook) => NodeKind::ChangerApply { name, hook },
                    None => NodeKind::VarInterp(name),
                }
            }
        }
    }

    fn macro_call(
        &self,
        token: &Token,
        source_name: &str,
        span: Span,
        next: &mut VecDeque<Shown>,
    ) -> NodeKind {
        if has_code_hook(token) {
            return NodeKind::Unsupported(format!("a hook in the arguments of `({source_name}:)`"));
        }
        let args = self.arguments(token, source_name);
        if source_name.starts_with('$') || source_name.starts_with('_') && !self.dialect.is_3_0 {
            return NodeKind::Macro(MacroNode {
                name: source_name.to_string(),
                args,
                hook: None,
                clauses: Vec::new(),
                span,
            });
        }
        let name = macros::normalize_macro_name(source_name);
        let hook = if macros::expects_hook(&name) {
            self.take_hook(next)
        } else {
            None
        };
        let clauses = if matches!(name.as_str(), "if" | "unless") {
            self.if_clauses(next)
        } else {
            Vec::new()
        };
        NodeKind::Macro(MacroNode {
            name,
            args,
            hook,
            clauses,
            span,
        })
    }

    fn arguments(&self, token: &Token, name: &str) -> Vec<Expr> {
        // The name has a `:` after it.
        let text = &self.text(token.inner)[name.len() + 1..];
        if text.trim().is_empty() {
            return Vec::new();
        }
        expr::parse_args(&mut ExprLexer::new(text, token.span.start))
    }

    /// Take the `(else-if:)` and `(else:)` that follow an if-block.
    fn if_clauses(&self, next: &mut VecDeque<Shown>) -> Vec<IfClause> {
        let mut clauses: Vec<IfClause> = Vec::new();
        while clauses.last().is_none_or(|clause| clause.kind != "else") {
            let gap = gap_length(next);
            let Some(Shown::Expression(token)) = next.get(gap) else {
                break;
            };
            let Kind::Macro { name: source_name } = &token.kind else {
                break;
            };
            let kind = macros::normalize_macro_name(source_name);
            // Without a hook it is an error, which the translation of the macro reports.
            let has_hook = matches!(
                next.get(
                    gap + 1
                        + next
                            .range(gap + 1..)
                            .take_while(|item| is_gap(item))
                            .count()
                ),
                Some(Shown::Hook { .. })
            );
            if !macros::is_if_clause(&kind) || !has_hook || has_code_hook(token) {
                break;
            }
            let mut args = self.arguments(token, source_name);
            let has_one_argument = args.len() == usize::from(kind != "else");
            if !has_one_argument {
                break;
            }
            let gap = self.nodes(next.drain(..gap).collect());
            next.pop_front();
            let Some(hook) = self.take_hook(next) else {
                break;
            };
            clauses.push(IfClause {
                gap,
                kind,
                cond: args.pop(),
                hook,
            });
        }
        clauses
    }
}

/// Whether Harlowe looks for a hook past this: whitespace and line breaks.
fn is_gap(item: &Shown) -> bool {
    match item {
        Shown::Text(text) => text.chars().all(is_js_whitespace),
        Shown::Element { tag, .. } => matches!(tag.as_str(), "br" | "tw-consecutive-br"),
        _ => false,
    }
}

fn gap_length(shown: &VecDeque<Shown>) -> usize {
    shown.iter().take_while(|item| is_gap(item)).count()
}

/// Whether the arguments of a macro call have a `[hook]`. If what is in it has an error,
/// Harlowe shows that in place of the call.
fn has_code_hook(token: &Token) -> bool {
    token.children.iter().any(|child| match child.kind {
        Kind::Hook { .. } => true,
        Kind::String => false,
        _ => has_code_hook(child),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html_util;

    const NEW: FormatVersion = FormatVersion::new(3, 3, 9);
    const OLD: FormatVersion = FormatVersion::new(3, 0, 2);

    /// The nodes as HTML, with macro calls as `(name)`, hooks as `name|[...]`, links as
    /// `[[text->passage]]` and what is refused as `{reason}`.
    fn show(nodes: &[Node]) -> String {
        nodes.iter().map(show_node).collect()
    }

    fn show_hook(hook: &Hook) -> String {
        let name = hook.name.as_ref().map(|name| {
            let bar = if hook.hidden { ')' } else { '|' };
            format!("{name}{bar}")
        });
        format!("{}[{}]", name.unwrap_or_default(), show(&hook.body))
    }

    fn show_node(node: &Node) -> String {
        match &node.kind {
            NodeKind::Text(text) => text
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
            NodeKind::Element {
                tag,
                attrs,
                children,
            } => {
                let attrs: String = attrs
                    .iter()
                    .map(|(name, value)| format!(" {name}=\"{}\"", value.replace('&', "&amp;")))
                    .collect();
                if html_util::is_void_element(tag) {
                    format!("<{tag}{attrs}>")
                } else {
                    format!("<{tag}{attrs}>{}</{tag}>", show(children))
                }
            }
            NodeKind::Macro(mac) => {
                let hook = mac.hook.as_ref().map(show_hook).unwrap_or_default();
                let clauses: String = mac
                    .clauses
                    .iter()
                    .map(|c| format!("{}({}){}", show(&c.gap), c.kind, show_hook(&c.hook)))
                    .collect();
                format!("({}){hook}{clauses}", mac.name)
            }
            NodeKind::Hook(hook) => show_hook(hook),
            NodeKind::Link(link) => format!(
                "[[{}->{}]]",
                show(&link.content),
                link.passage.as_deref().unwrap_or("?")
            ),
            NodeKind::VarInterp(name) => name.clone(),
            NodeKind::ChangerApply { name, hook } => format!("{name}{}", show_hook(hook)),
            NodeKind::Unsupported(reason) => format!("{{{reason}}}"),
        }
    }

    fn shown(source: &str, version: FormatVersion) -> String {
        show(&parse(source, version).body)
    }

    /// The expected HTML is what the renderers of Harlowe 3.3.9, 3.3.4 and 3.2.2 make, and
    /// Chrome of that.
    #[test]
    fn text_is_drawn_as_harlowe_draws_it() {
        for (source, html) in [
            ("You board the bus and ride back to the university.", "You board the bus and ride back to the university."),
            ("Wait... no—yes: ‘fine’ = $5 + 1 @ home ~ a^b | c", "Wait... no—yes: ‘fine’ = $5 + 1 @ home ~ a^b | c"),
            ("AT&T &amp; &lt;b&gt; &copy; 1 < 2 > 0", "AT&amp;T &amp; &lt;b&gt; © 1 &lt; 2 &gt; 0"),
            ("''bold'' //it// ^^up^^ ~~gone~~ *a* **b** ***c***", "<b>bold</b> <i>it</i> <sup>up</sup> <s>gone</s> <em>a</em> <strong>b</strong> <strong><em>c</em></strong>"),
            ("''a//b''c//", "<b>a//b</b>c//"),
            ("5 * 3 * 2 and **", "5 <em> 3 </em> 2 and **"),
            ("http://example.com//x ''y''", "http://example.com//x <b>y</b>"),
            ("a\nb\n\nc\n\n\nd", "a<br>b<br><tw-consecutive-br></tw-consecutive-br>c<br><tw-consecutive-br></tw-consecutive-br><tw-consecutive-br></tw-consecutive-br>d"),
            ("a\\\nb", "ab"),
            ("# One\n#Two\n #### Four ####\nx # no", "<h1>One</h1><h1>Two</h1><h4>Four ####</h4>x # no"),
            ("* a\n** b\n* c\nd\n0. one\n0.0. in", "<ul><li>a</li><ul><li>b</li></ul><li>c</li></ul>d<br><ol><li>one</li><ol><li>in</li></ol></ol>"),
            ("---\na --- b\n  -----  \nc", "<hr>a --- b<br><hr>c"),
            ("==>\nright\n=><=\nmid\n<==\nleft", "<tw-align style=\"text-align: right;\">right<br></tw-align>\n<tw-align style=\"text-align: center; max-width:50%; margin-left: auto; margin-right: auto;\">mid<br></tw-align>\nleft"),
            ("=|\none\n|=\ntwo", "<tw-columns><tw-column type=\"right\" style=\"width:50%; margin-left: 1em; margin-right: 0em;\">one<br></tw-column>\n<tw-column type=\"left\" style=\"width:50%; margin-left: 0em; margin-right: 1em;\">two</tw-column>\n</tw-columns>"),
            ("`''raw'' [[x]]` ``a`b``", "<tw-verbatim>''raw'' [[x]]</tw-verbatim> <tw-verbatim>a`b</tw-verbatim>"),
            ("a <!-- hidden --> b", "a  b"),
            ("<b>x</b> <i class=\"a\" id='c'>y</i>", "<b data-raw=\"\">x</b> <i class=\"a\" id=\"c\" data-raw=\"\">y</i>"),
            ("<b>a<i>b</b>c</i>", "<b data-raw=\"\">a<i data-raw=\"\">b</i></b><i data-raw=\"\">c</i>"),
            ("<img src=\"a.png\"> <hr> <br>", "<img src=\"a.png\" data-raw=\"\"> <hr data-raw=\"\"> <br data-raw=\"\">"),
            ("<table><tr><td>1</td></tr></table>", "<table data-raw=\"\"><tbody><tr data-raw=\"\"><td data-raw=\"\">1</td></tr></tbody></table>"),
            ("<table>\n<tr>\n<td>1</td>\n</tr>\n</table>", "<table data-raw=\"\"><tbody><tr data-raw=\"\"><td data-raw=\"\">1</td></tr></tbody></table>"),
            ("<p>a<div>b</div>c</p>", "<p data-raw=\"\">a</p><div data-raw=\"\">b</div>c<p></p>"),
            ("I <3 you", "I &lt;3 you"),
            ("<a href=\"x?a=1&amp;b=2\">q</a>", "<a href=\"x?a=1&amp;b=2\" data-raw=\"\">q</a>"),
        ] {
            for version in [NEW, FormatVersion::new(3, 3, 4), FormatVersion::new(3, 2, 2)] {
                assert_eq!(shown(source, version), html, "{source:?} in {version:?}");
            }
        }
    }

    /// The same of Harlowe 3.0.2, where it is not the same.
    #[test]
    fn harlowe_3_0_has_no_consecutive_line_breaks() {
        assert_eq!(
            shown("a\nb\n\nc\n\n\nd", OLD),
            "a<br>b<br><br>c<br><br><br>d"
        );
    }

    /// Whitespace and line breaks are content except between a macro that takes a hook and
    /// the hook.
    #[test]
    fn hooks_are_attached_to_the_macro_before() {
        for (source, expected) in [
            ("(print: 1) (print: 2)", "(print) (print)"),
            ("(print: 1)\n(print: 2)", "(print)<br>(print)"),
            ("(if: true)[A] (print: 2)", "(if)[A] (print)"),
            ("(if: true) \n[A]", "(if)[A]"),
            ("(if: true)\\\n[A]", "(if)[A]"),
            ("(if: true)", "(if)"),
            ("(set: $x to 1) [text]", "(set) [text]"),
            ("(print: 1)[[Start]]", "(print)[[Start->Start]]"),
            ("(link-goto: \"a\",\"b\")[x]", "(linkgoto)[x]"),
            ("(color: red) [x] y", "(color)[x] y"),
            (
                "(transition: \"dissolve\")[[[A->b c]]]",
                "(transition)[[[A->b c]]]",
            ),
            ("(if: $x)[yes](else:)[no]", "(if)[yes](else)[no]"),
            ("(if: $x)[A] \n(else:)[B]", "(if)[A] <br>(else)[B]"),
            (
                "(if: $x)[a](elseif: $y)[b](else-if: $z)[c](else:)[d](else:)[e]",
                "(if)[a](elseif)[b](elseif)[c](else)[d](else)[e]",
            ),
            (
                "(if: $x)[Some text (in parens).](else:)[no]",
                "(if)[Some text (in parens).](else)[no]",
            ),
            ("(if: $x)[(set: $y to 2)]", "(if)[(set)]"),
            ("Score: $total points, _x's.", "Score: $total points, _x's."),
            ("$c [x]", "$c[x]"),
            ("[Click me]<But-ton|", "button|[Click me]"),
            ("|a>[x] |b)[y]", "a|[x] b)[y]"),
            (
                "(if: $x)[\\ \n [Sneak]<sneak|\n](else:)[no]",
                "(if)[\\ <br> sneak|[Sneak]<br>](else)[no]",
            ),
            (
                "(if: true)[`[X]`](else:)[`[Y]`]",
                "(if)[<tw-verbatim>[X]</tw-verbatim>](else)[<tw-verbatim>[Y]</tw-verbatim>]",
            ),
        ] {
            assert_eq!(shown(source, NEW), expected, "{source:?}");
        }
    }

    #[test]
    fn markup_without_a_translation_is_refused() {
        for (source, reason) in [
            ("a (set: $x to 1", "without the `)`"),
            ("a <b $x", "in an HTML tag"),
            ("<<if $x>>", "`<<`"),
            ("<script>a()</script>", "`<script>`"),
            ("(prompt: [Oh.], \"\")", "a hook in the arguments"),
        ] {
            let shown = shown(source, NEW);
            assert!(
                shown.contains('{') && shown.contains(reason),
                "{source:?}: {shown}"
            );
        }
        assert!(shown("a", FormatVersion::new(2, 1, 0)).starts_with('{'));
    }
}
