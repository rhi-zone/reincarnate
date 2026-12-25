//! The lexer of Harlowe's markup: the modules `lexer`, `markup` and `patterns` of the story
//! format, in the versions 3.0.2, 3.2.1, 3.2.2, 3.3.1, 3.3.4, 3.3.5, 3.3.7 and 3.3.9.
//!
//! At each position the rules of the current mode are tried in the order Harlowe has them.
//! A token that ends a pair takes the tokens since the nearest token that starts it as its
//! children; one that starts a pair that never ends stays, and is shown as text.
//!
//! What a macro call has between its parentheses is lexed only as far as needed to find
//! where it ends (`super::lexer` reads it): strings, hooks, links and nested parentheses.

use super::ast::Span;
use super::FormatVersion;

/// How a version of Harlowe reads markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialect {
    /// Harlowe 3.0: an item of a list and a heading are one token up to the end of the
    /// line, strings are lexed like the rest of a macro call, a macro call has no hooks in
    /// it, and `[=`, `{=` and `<tw-consecutive-br>` do not exist.
    pub is_3_0: bool,
    /// The content of a hook is lexed again when it is shown, as the start of a text.
    pub rereads_hooks: bool,
    /// Before 3.3.4: `-->` in a macro call does not end a comment, `)` in a hook ends the
    /// macro call it is in, and an empty HTML element written `<a />` is an opening tag.
    pub is_before_3_3_4: bool,
    /// Whether a link to the passage that is shown counts as a link to a visited one
    /// (`passageNameVisited`).
    pub visits_include_present: bool,
}

impl Dialect {
    /// The dialects that a version may have: one if its source was read, those of the
    /// versions around it that were read if not, or none if it is outside of these.
    pub fn of_version(version: FormatVersion) -> Vec<Self> {
        const READ: &[(FormatVersion, Dialect)] = &[
            (
                FormatVersion::new(3, 0, 2),
                Dialect {
                    is_3_0: true,
                    rereads_hooks: true,
                    is_before_3_3_4: true,
                    visits_include_present: true,
                },
            ),
            (FormatVersion::new(3, 2, 1), DIALECT_3_2),
            (FormatVersion::new(3, 2, 2), DIALECT_3_2),
            (
                FormatVersion::new(3, 3, 1),
                Dialect {
                    rereads_hooks: false,
                    visits_include_present: false,
                    ..DIALECT_3_2
                },
            ),
            (FormatVersion::new(3, 3, 4), DIALECT_3_3_4),
            (FormatVersion::new(3, 3, 5), DIALECT_3_3_4),
            (FormatVersion::new(3, 3, 7), DIALECT_3_3_4),
            (FormatVersion::new(3, 3, 9), DIALECT_3_3_4),
        ];
        const DIALECT_3_2: Dialect = Dialect {
            is_3_0: false,
            rereads_hooks: true,
            is_before_3_3_4: true,
            visits_include_present: true,
        };
        const DIALECT_3_3_4: Dialect = Dialect {
            is_3_0: false,
            rereads_hooks: false,
            is_before_3_3_4: false,
            visits_include_present: false,
        };
        let before = READ.iter().rev().find(|(read, _)| *read <= version);
        let after = READ.iter().find(|(read, _)| *read >= version);
        match (before, after) {
            (Some((_, before)), Some((_, after))) if before == after => vec![*before],
            (Some((_, before)), Some((_, after))) => vec![*before, *after],
            _ => Vec::new(),
        }
    }
}

/// How an `==>` line aligns what follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
    Justify,
    /// Centered on this percentage of the width.
    Percent(u32),
}

/// What an `=|=` line starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// `left`, `right` or `center`, or `None` if the line ends the columns.
    pub side: Option<&'static str>,
    pub width: usize,
    pub margin_left: usize,
    pub margin_right: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Markup of Twine 1 or SugarCube, for which Harlowe shows an error.
    Error,
    Hr,
    Bulleted(usize),
    Numbered(usize),
    Heading(usize),
    Align(Align),
    Column(Column),
    Br,
    EscapedLine,
    Url,
    Tag,
    ScriptStyleTag,
    /// `[[text->passage]]`
    Link {
        text: Span,
        passage: Span,
    },
    /// `$name`
    Variable,
    /// `_name`
    TempVariable,
    UnclosedHook {
        name: Option<String>,
        hidden: bool,
    },
    UnclosedCollapsed,

    // What starts a pair
    MacroFront {
        name: String,
    },
    GroupingFront,
    SingleQuote,
    DoubleQuote,
    HookFront,
    HookPrependedFront {
        name: String,
        hidden: bool,
    },
    EmFront,
    StrongFront,
    BoldFront,
    ItalicFront,
    StrikeFront,
    SupFront,
    CommentFront,
    VerbatimFront(usize),
    CollapsedFront,

    // Pairs
    Macro {
        name: String,
    },
    Grouping,
    String,
    Hook {
        name: Option<String>,
        hidden: bool,
    },
    Em,
    Strong,
    Bold,
    Italic,
    Strike,
    Sup,
    Comment,
    Verbatim,
    Collapsed,
}

/// A token. Its positions are in the text that `lex` was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub span: Span,
    /// The text without the delimiters of a pair, or without the mark of a list item or
    /// heading of Harlowe 3.0.
    pub inner: Span,
    pub children: Vec<Token>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Markup,
    Macro,
    String,
}

/// A token that may end a pair.
struct Back {
    len: usize,
    /// The kind of the pair if `front` starts it.
    pair: fn(&Kind) -> Option<Kind>,
    /// Whether the start of a pair keeps the token from ending one outside of it.
    is_barrier: fn(&Kind, Dialect) -> bool,
    /// The name that `]<name|` gives a hook, and whether it is hidden.
    hook: Option<(String, bool)>,
}

/// Lex `source` from `start` to `end`.
pub fn lex(source: &str, span: Span, dialect: Dialect) -> Vec<Token> {
    let mut lexer = Lexer {
        text: &source[..span.end],
        pos: span.start,
        text_start: span.start,
        dialect,
        tokens: Vec::new(),
        fronts: Vec::new(),
        is_after_text: false,
    };
    while lexer.pos < span.end {
        if !lexer.token() {
            lexer.is_after_text |= lexer.tokens.is_empty();
            lexer.pos += lexer.rest().chars().next().map_or(1, char::len_utf8);
        }
    }
    lexer.flush_text();
    lexer.tokens
}

struct Lexer<'a> {
    /// The source up to the end of what is lexed.
    text: &'a str,
    pos: usize,
    /// Where the text begins that no token has yet.
    text_start: usize,
    dialect: Dialect,
    tokens: Vec<Token>,
    /// The tokens that start a pair and have no end yet.
    fronts: Vec<usize>,
    /// Whether the text began with something that is not a token.
    is_after_text: bool,
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn mode(&self) -> Mode {
        match self.fronts.last().map(|&i| &self.tokens[i].kind) {
            Some(Kind::MacroFront { .. } | Kind::GroupingFront) => Mode::Macro,
            Some(Kind::SingleQuote | Kind::DoubleQuote) if self.dialect.is_3_0 => Mode::Macro,
            Some(Kind::SingleQuote | Kind::DoubleQuote) => Mode::String,
            _ => Mode::Markup,
        }
    }

    fn flush_text(&mut self) {
        if self.text_start < self.pos {
            let span = Span::new(self.text_start, self.pos);
            self.tokens.push(Token {
                kind: Kind::Text,
                span,
                inner: span,
                children: Vec::new(),
            });
        }
    }

    fn push(&mut self, kind: Kind, len: usize) {
        self.flush_text();
        let span = Span::new(self.pos, self.pos + len);
        self.tokens.push(Token {
            kind,
            span,
            inner: span,
            children: Vec::new(),
        });
        self.pos = span.end;
        self.text_start = span.end;
    }

    fn front(&mut self, kind: Kind, len: usize) -> bool {
        self.push(kind, len);
        self.fronts.push(self.tokens.len() - 1);
        true
    }

    fn single(&mut self, kind: Kind, len: usize) -> bool {
        self.push(kind, len);
        true
    }

    /// End the nearest pair that `back` can end. Returns whether there is one.
    fn back(&mut self, back: Back) -> bool {
        let mut nearest = self.fronts.iter().rposition(|&i| {
            let kind = &self.tokens[i].kind;
            (back.pair)(kind).is_some() || (back.is_barrier)(kind, self.dialect)
        });
        nearest = nearest.filter(|&i| (back.pair)(&self.tokens[self.fronts[i]].kind).is_some());
        let Some(front_index) = nearest else {
            return false;
        };
        self.flush_text();
        let index = self.fronts[front_index];
        self.fronts.truncate(front_index);
        let children = self.tokens.split_off(index + 1);
        let front = self.tokens.pop().expect("the start is a token");
        let end = self.pos + back.len;
        let mut kind = (back.pair)(&front.kind).expect("it was found to start the pair");
        if let (Kind::Hook { name, hidden }, Some(hook)) = (&mut kind, back.hook) {
            (*name, *hidden) = (Some(hook.0), hook.1);
        }
        self.tokens.push(Token {
            kind,
            span: Span::new(front.span.start, end),
            inner: Span::new(front.span.end, self.pos),
            children,
        });
        self.pos = end;
        self.text_start = end;
        true
    }

    /// Lex the token at the current position, if there is one.
    fn token(&mut self) -> bool {
        match self.mode() {
            Mode::Markup => self.markup_token(),
            Mode::Macro => self.macro_token(),
            Mode::String => self.string_token(),
        }
    }

    /// Whether the rules for what starts a line apply.
    fn is_at_line_start(&self) -> bool {
        self.text_start == self.pos
            && match self.tokens.last().map(|token| &token.kind) {
                None => !self.is_after_text,
                Some(
                    Kind::Br
                    | Kind::Hr
                    | Kind::Bulleted(_)
                    | Kind::Numbered(_)
                    | Kind::Heading(_)
                    | Kind::Align(_),
                ) => true,
                Some(Kind::Column(_) | Kind::EscapedLine) => !self.dialect.is_3_0,
                Some(_) => false,
            }
    }

    fn markup_token(&mut self) -> bool {
        if self.is_at_line_start() && self.line_start() {
            return true;
        }
        if self.shared_token() {
            return true;
        }
        let rest = self.rest();
        let next = |i: usize| rest.as_bytes().get(i).copied();
        match rest.as_bytes()[0] {
            b'<' => {
                if is_twine1_macro(rest) {
                    self.single(Kind::Error, 2)
                } else if rest.starts_with("<!--") {
                    self.front(Kind::CommentFront, 4)
                } else if let Some(len) = script_style_tag(rest, self.dialect) {
                    self.single(Kind::ScriptStyleTag, len)
                } else if let Some(len) = tag(rest) {
                    self.single(Kind::Tag, len)
                } else {
                    false
                }
            }
            b'*' => {
                self.back(markup_back(1, |kind| {
                    matches!(kind, Kind::EmFront).then_some(Kind::Em)
                })) || next(1) == Some(b'*')
                    && self.back(markup_back(2, |kind| {
                        matches!(kind, Kind::StrongFront).then_some(Kind::Strong)
                    }))
                    || if next(1) == Some(b'*') {
                        self.front(Kind::StrongFront, 2)
                    } else {
                        self.front(Kind::EmFront, 1)
                    }
            }
            b'\'' if next(1) == Some(b'\'') => {
                self.back(markup_back(2, |kind| {
                    matches!(kind, Kind::BoldFront).then_some(Kind::Bold)
                })) || self.front(Kind::BoldFront, 2)
            }
            b'/' if next(1) == Some(b'/') => {
                self.back(markup_back(2, |kind| {
                    matches!(kind, Kind::ItalicFront).then_some(Kind::Italic)
                })) || self.front(Kind::ItalicFront, 2)
            }
            b'~' if next(1) == Some(b'~') => {
                self.back(markup_back(2, |kind| {
                    matches!(kind, Kind::StrikeFront).then_some(Kind::Strike)
                })) || self.front(Kind::StrikeFront, 2)
            }
            b'^' if next(1) == Some(b'^') => {
                self.back(markup_back(2, |kind| {
                    matches!(kind, Kind::SupFront).then_some(Kind::Sup)
                })) || self.front(Kind::SupFront, 2)
            }
            b'-' if rest.starts_with("-->") => self.comment_back(),
            b'|' => {
                let Some((name, terminator)) = name_at(rest, 1, b">)") else {
                    return false;
                };
                let (name, hidden) = (name.to_string(), terminator == b')');
                let len = 1 + name.len() + 1;
                if next(len) != Some(b'[') {
                    false
                } else if self.dialect.is_3_0 || next(len + 1) != Some(b'=') {
                    self.front(Kind::HookPrependedFront { name, hidden }, len + 1)
                } else {
                    let equals = run(&rest[len + 1..], |c| c == '=');
                    let name = Some(name);
                    self.single(Kind::UnclosedHook { name, hidden }, len + 1 + equals)
                }
            }
            b'[' => {
                self.hook_front()
                    || self.unclosed(Kind::UnclosedHook {
                        name: None,
                        hidden: false,
                    })
            }
            b']' => {
                if self.hook_back() {
                    return true;
                }
                let Some(open) = next(1).filter(|c| b"<(".contains(c)) else {
                    return false;
                };
                let Some((name, _)) = name_at(rest, 2, b"|") else {
                    return false;
                };
                self.back(Back {
                    len: 2 + name.len() + 1,
                    pair: |kind| {
                        matches!(kind, Kind::HookFront).then_some(Kind::Hook {
                            name: None,
                            hidden: false,
                        })
                    },
                    is_barrier: |kind, _| matches!(kind, Kind::VerbatimFront(_)),
                    hook: Some((name.to_string(), open == b'(')),
                })
            }
            b'`' => {
                let len = run(rest, |c| c == '`');
                self.verbatim_back(len) || self.front(Kind::VerbatimFront(len), len)
            }
            b'{' => self.unclosed(Kind::UnclosedCollapsed) || self.front(Kind::CollapsedFront, 1),
            b'}' => self.back(markup_back(1, |kind| {
                matches!(kind, Kind::CollapsedFront).then_some(Kind::Collapsed)
            })),
            b'\\' if next(1) == Some(b'\n') => {
                let len = if next(2) == Some(b'\\') { 3 } else { 2 };
                self.single(Kind::EscapedLine, len)
            }
            b'\n' if next(1) == Some(b'\\') => self.single(Kind::EscapedLine, 2),
            b'\n' => self.single(Kind::Br, 1),
            _ => match url(rest) {
                Some(len) => self.single(Kind::Url, len),
                None => false,
            },
        }
    }

    /// End the nearest verbatim text that starts with the same number of backquotes.
    fn verbatim_back(&mut self, len: usize) -> bool {
        let is_front = |&i: &usize| self.tokens[i].kind == Kind::VerbatimFront(len);
        let Some(front) = self.fronts.iter().rposition(is_front) else {
            return false;
        };
        self.fronts.truncate(front + 1);
        self.back(Back {
            len,
            pair: |kind| matches!(kind, Kind::VerbatimFront(_)).then_some(Kind::Verbatim),
            is_barrier: |_, _| false,
            hook: None,
        })
    }

    /// The tokens that markup and macro calls have in common.
    fn shared_token(&mut self) -> bool {
        let rest = self.rest();
        match rest.as_bytes()[0] {
            b'(' => match macro_name(rest, self.dialect) {
                Some(name) => {
                    let name = name.to_string();
                    self.front(Kind::MacroFront { name }, 1)
                }
                None => false,
            },
            b')' => self.back(Back {
                len: 1,
                pair: |kind| match kind {
                    Kind::MacroFront { name } => Some(Kind::Macro { name: name.clone() }),
                    Kind::GroupingFront => Some(Kind::Grouping),
                    _ => None,
                },
                is_barrier: |kind, dialect| {
                    matches!(kind, Kind::SingleQuote | Kind::DoubleQuote)
                        || matches!(kind, Kind::HookFront) && !dialect.is_before_3_3_4
                },
                hook: None,
            }),
            b'[' if rest.starts_with("[[") => match link(rest) {
                Some((text, passage, len)) => {
                    let at = |(start, end)| Span::new(self.pos + start, self.pos + end);
                    let (text, passage) = (at(text), at(passage));
                    self.single(Kind::Link { text, passage }, len)
                }
                None => false,
            },
            b'$' => match variable_name(&rest[1..], false) {
                Some(len) => self.single(Kind::Variable, 1 + len),
                None => false,
            },
            b'_' => match variable_name(&rest[1..], self.dialect.is_3_0) {
                Some(len) => self.single(Kind::TempVariable, 1 + len),
                None => false,
            },
            _ => false,
        }
    }

    fn macro_token(&mut self) -> bool {
        if self.shared_token() {
            return true;
        }
        let rest = self.rest();
        let has_hooks = !self.dialect.is_3_0;
        match rest.as_bytes()[0] {
            b'[' if has_hooks => self.hook_front(),
            b']' if has_hooks => self.hook_back(),
            b'-' if rest.starts_with("-->") && !self.dialect.is_before_3_3_4 => self.comment_back(),
            b'(' => self.front(Kind::GroupingFront, 1),
            // The possessive, or an escaped character: neither starts a string.
            b'\'' if rest[1..].starts_with(['s', 'S']) && rest[2..].starts_with(is_space) => {
                self.pos += 2;
                true
            }
            _ => self.string_token(),
        }
    }

    fn string_token(&mut self) -> bool {
        let rest = self.rest();
        match rest.as_bytes()[0] {
            b'\\' if rest[1..].starts_with(|c| c != '\n') => {
                self.pos += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                true
            }
            b'\'' => {
                self.back(string_back(|kind| {
                    matches!(kind, Kind::SingleQuote).then_some(Kind::String)
                })) || self.front(Kind::SingleQuote, 1)
            }
            b'"' => {
                self.back(string_back(|kind| {
                    matches!(kind, Kind::DoubleQuote).then_some(Kind::String)
                })) || self.front(Kind::DoubleQuote, 1)
            }
            _ => false,
        }
    }

    fn hook_front(&mut self) -> bool {
        (self.dialect.is_3_0 || !self.rest()[1..].starts_with('='))
            && self.front(Kind::HookFront, 1)
    }

    fn hook_back(&mut self) -> bool {
        let rest = self.rest();
        let names_a_hook = rest[1..].starts_with(['<', '(']) && name_at(rest, 2, b"|").is_some();
        !names_a_hook
            && self.back(markup_back(1, |kind| match kind {
                Kind::HookFront => Some(Kind::Hook {
                    name: None,
                    hidden: false,
                }),
                Kind::HookPrependedFront { name, hidden } => Some(Kind::Hook {
                    name: Some(name.clone()),
                    hidden: *hidden,
                }),
                _ => None,
            }))
    }

    fn comment_back(&mut self) -> bool {
        self.back(Back {
            len: 3,
            pair: |kind| matches!(kind, Kind::CommentFront).then_some(Kind::Comment),
            is_barrier: |_, _| false,
            hook: None,
        })
    }

    /// `[=` or `{=`
    fn unclosed(&mut self, kind: Kind) -> bool {
        let equals = run(&self.rest()[1..], |c| c == '=');
        !self.dialect.is_3_0 && equals > 0 && self.single(kind, 1 + equals)
    }

    /// What only starts a line: rules, list items, headings, alignments and columns.
    fn line_start(&mut self) -> bool {
        let rest = self.rest();
        let indent = run(rest, is_space);
        let line = &rest[indent..];
        let count = |c: char| run(line, |x| x == c);
        // The length of a line that has nothing after its first `len` bytes.
        let whole_line = |len: usize| {
            let end = len + run(&line[len..], is_space);
            match line[end..].chars().next() {
                None => Some(indent + end),
                Some('\n') => Some(indent + end + 1),
                Some(_) => None,
            }
        };
        match line.as_bytes().first() {
            Some(b'-') if count('-') >= 3 => match whole_line(count('-')) {
                Some(len) => self.single(Kind::Hr, len),
                None => false,
            },
            Some(b'*') => {
                let depth = count('*');
                self.item(Kind::Bulleted(depth), indent, depth)
            }
            Some(b'0') => {
                let mut depth = 0;
                while line[2 * depth..].starts_with("0.") {
                    depth += 1;
                }
                depth > 0 && self.item(Kind::Numbered(depth), indent, 2 * depth)
            }
            Some(b'#') => {
                let depth = count('#').min(6);
                let spaces = run(&line[depth..], is_space);
                if !self.dialect.is_3_0 {
                    return self.single(Kind::Heading(depth), indent + depth + spaces);
                }
                let start = depth + spaces;
                if self.whole_line_item(Kind::Heading(depth), indent, start) {
                    true
                } else if spaces > 0 {
                    // The last of the whitespace is the text.
                    let last = line[..start].chars().next_back().map_or(0, char::len_utf8);
                    self.whole_line_item(Kind::Heading(depth), indent, start - last)
                } else {
                    // The last `#` is the text.
                    depth > 1 && self.whole_line_item(Kind::Heading(depth - 1), indent, depth - 1)
                }
            }
            Some(b'=' | b'<' | b'|') => {
                let mark = run(line, |c| matches!(c, '=' | '<' | '>' | '|'));
                let kind = align(&line[..mark])
                    .map(Kind::Align)
                    .or_else(|| column(&line[..mark]).map(Kind::Column));
                match (kind, whole_line(mark)) {
                    (Some(kind), Some(len)) => self.single(kind, len),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// An item of a list, whose mark of `mark` bytes has whitespace after it.
    fn item(&mut self, kind: Kind, indent: usize, mark: usize) -> bool {
        let line = &self.rest()[indent..];
        let spaces = run(&line[mark..], is_space);
        if spaces == 0 {
            return false;
        }
        let start = mark + spaces;
        if !self.dialect.is_3_0 {
            return self.single(kind, indent + start);
        }
        // The last of more than one whitespace is the text if there is no other.
        let last = line[..start].chars().next_back().map_or(0, char::len_utf8);
        self.whole_line_item(kind.clone(), indent, start)
            || spaces > last && self.whole_line_item(kind, indent, start - last)
    }

    /// An item of a list or a heading of Harlowe 3.0, whose text begins `start` bytes after
    /// the indentation. Returns whether it has any text.
    fn whole_line_item(&mut self, kind: Kind, indent: usize, start: usize) -> bool {
        let text = &self.rest()[indent + start..];
        let mut len = 0;
        loop {
            let rest = &text[len..];
            if let Some(next) = rest.strip_prefix("\\\n") {
                len += if next.starts_with('\\') { 3 } else { 2 };
            } else if rest.starts_with("\n\\") {
                len += 2;
            } else if let Some(c) = rest.chars().next().filter(|&c| c != '\n') {
                len += c.len_utf8();
            } else {
                break;
            }
        }
        if len == 0 {
            return false;
        }
        let start = self.pos + indent + start;
        let inner = Span::new(start, start + len);
        let children = lex(self.text, inner, self.dialect);
        let ends_with_break = self.text[inner.end..].starts_with('\n');
        self.push(kind, inner.end + usize::from(ends_with_break) - self.pos);
        let token = self.tokens.last_mut().expect("it was just added");
        token.inner = inner;
        token.children = children;
        true
    }
}

/// A token that ends a pair of markup, which it does not out of a verbatim text.
fn markup_back(len: usize, pair: fn(&Kind) -> Option<Kind>) -> Back {
    Back {
        len,
        pair,
        is_barrier: |kind, _| matches!(kind, Kind::VerbatimFront(_)),
        hook: None,
    }
}

fn string_back(pair: fn(&Kind) -> Option<Kind>) -> Back {
    Back {
        len: 1,
        pair,
        is_barrier: |_, _| false,
        hook: None,
    }
}

/// The length of the longest prefix of characters that `is` accepts.
fn run(text: &str, is: impl Fn(char) -> bool) -> usize {
    text.find(|c| !is(c)).unwrap_or(text.len())
}

/// Harlowe's `ws`: whitespace other than line breaks.
fn is_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\u{c}' | '\t' | '\u{b}' | '\u{a0}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// Harlowe's `anyLetterStrict`, but for `-`. Its class of surrogates has every character
/// outside of the Basic Multilingual Plane.
fn is_letter(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '_' | '\u{c0}'..='\u{ff}' | 'Ő' | 'ő' | 'Ű' | 'ű' | 'Ÿ' | '\u{10000}'..)
}

fn is_name_char(c: char) -> bool {
    is_letter(c) || c == '-'
}

/// The name of a macro or a hook from `start`, and the one of `terminators` after it.
fn name_at<'a>(text: &'a str, start: usize, terminators: &[u8]) -> Option<(&'a str, u8)> {
    let name = &text[start..][..run(&text[start..], is_name_char)];
    let terminator = *text.as_bytes().get(start + name.len())?;
    (!name.is_empty() && terminators.contains(&terminator)).then_some((name, terminator))
}

/// The name of the macro that a call starting with `(` calls, with the sigil of a variable.
fn macro_name(text: &str, dialect: Dialect) -> Option<&str> {
    let sigil = usize::from(text[1..].starts_with(['$']));
    let (name, _) = name_at(text, 1 + sigil, b":")?;
    let is_name = sigil == 0 || !dialect.is_3_0 || variable_name(name, false) == Some(name.len());
    let end = 1 + sigil + name.len();
    (is_name && !text[end + 1..].starts_with('/')).then(|| &text[1..end])
}

/// The length of the name of a variable, which has something other than digits and `_`. With
/// `ends_word`, the name ends where a word (`\b`) ends.
fn variable_name(text: &str, ends_word: bool) -> Option<usize> {
    let has_letter = |name: &str| name.contains(|c: char| !c.is_ascii_digit() && c != '_');
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut name = &text[..run(text, is_letter)];
    while has_letter(name) {
        let next = text[name.len()..].chars().next();
        if !ends_word || name.ends_with(is_word) != next.is_some_and(is_word) {
            return Some(name.len());
        }
        name = &name[..name.len() - name.chars().next_back().map_or(0, char::len_utf8)];
    }
    None
}

type Range = (usize, usize);

/// The text, passage and length of a link: `[[text->passage]]`, `[[passage<-text]]`,
/// `[[text|passage]]` or `[[passage]]`.
fn link(rest: &str) -> Option<(Range, Range, usize)> {
    let content = &rest[2..];
    if content.starts_with('[') {
        return None;
    }
    if let Some(end) = content
        .find(']')
        .filter(|&i| content[i..].starts_with("]]"))
    {
        let inside = &content[..end];
        let len = 2 + end + 2;
        let arrow = inside.rfind("->").map(|i| (i, 2));
        let bar = inside.rfind('|').map(|i| (i, 1));
        if let Some((at, width)) = arrow.max(bar) {
            return Some(((2, 2 + at), (2 + at + width, 2 + end), len));
        }
        if let Some(at) = inside.find("<-") {
            return Some(((2 + at + 2, 2 + end), (2, 2 + at), len));
        }
    }
    let end = content.find("]]")?;
    let is_name = end > 0 && !content[..end].contains('|');
    is_name.then_some(((2, 2 + end), (2, 2 + end), 2 + end + 2))
}

/// Whether the text may be `<<macro>>`. Harlowe finds the end by reading strings in it; this
/// holds for some text without an end that Harlowe finds, too.
fn is_twine1_macro(rest: &str) -> bool {
    let Some(content) = rest.strip_prefix("<<") else {
        return false;
    };
    content.starts_with(|c: char| c != '>' && !super::translate::is_js_whitespace(c))
        && content.contains(">>")
}

/// The length of the attributes of a tag and the `>` after them.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in rest.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '>' => return Some(i + 1),
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None => {}
        }
    }
    None
}

fn tag(rest: &str) -> Option<usize> {
    let name = 1 + usize::from(rest[1..].starts_with('/'));
    if !rest[name..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(name + tag_end(&rest[name..])?)
}

/// `<script>`, `<style>` or `<textarea>` with its content.
fn script_style_tag(rest: &str, dialect: Dialect) -> Option<usize> {
    let names: &[&str] = if dialect.is_3_0 {
        &["script", "style"]
    } else {
        &["script", "style", "textarea"]
    };
    let has_name = |text: &str, name: &str| {
        text.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
    };
    let name = names.iter().find(|name| has_name(&rest[1..], name))?;
    let start = 1 + name.len();
    let content = start + tag_end(&rest[start..])?;
    let end = rest[content..].match_indices("</").find(|(i, _)| {
        let after = &rest[content + i + 2..];
        has_name(after, name) && after[name.len()..].starts_with('>')
    })?;
    Some(content + end.0 + 2 + name.len() + 1)
}

fn url(rest: &str) -> Option<usize> {
    const SCHEMES: &[&str] = &["https", "http", "mailto", "javascript", "ftp", "data"];
    let scheme = SCHEMES.iter().find(|scheme| {
        rest.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            && rest[scheme.len()..].starts_with("://")
    })?;
    let start = scheme.len() + 3;
    let address = &rest[start..];
    let address = &address[..run(address, |c| {
        c != '<' && !super::translate::is_js_whitespace(c)
    })];
    let (last, c) = address
        .char_indices()
        .rfind(|(_, c)| !matches!(c, '.' | ',' | ':' | ';' | '"' | '\'' | ')' | ']'))?;
    (last > 0).then_some(start + last + c.len_utf8())
}

fn align(mark: &str) -> Option<Align> {
    let is_equals = |s: &str| s.bytes().all(|b| b == b'=');
    if let Some((left, right)) = mark.split_once("><") {
        if left.is_empty() || right.is_empty() || !is_equals(left) || !is_equals(right) {
            return None;
        }
        // `Math.round` of a number that is not negative.
        let position = left.len() as f64 / (mark.len() - 2) as f64 * 50.0;
        return Some(match (position + 0.5).floor() as u32 {
            25 => Align::Center,
            position => Align::Percent(position),
        });
    }
    if let Some(inner) = mark.strip_prefix('<') {
        return match inner.strip_suffix('>') {
            Some(inner) => (inner.len() >= 2 && is_equals(inner)).then_some(Align::Justify),
            None => (!inner.is_empty() && is_equals(inner)).then_some(Align::Left),
        };
    }
    let inner = mark.strip_suffix('>')?;
    (inner.len() >= 2 && is_equals(inner)).then_some(Align::Right)
}

fn column(mark: &str) -> Option<Column> {
    let margin_left = run(mark, |c| c == '=');
    let width = run(&mark[margin_left..], |c| c == '|');
    let after = &mark[margin_left + width..];
    let margin_right = run(after, |c| c == '=');
    if width == 0 {
        return None;
    }
    let column = |side| Column {
        side,
        width,
        margin_left,
        margin_right,
    };
    match (margin_left > 0, margin_right > 0, &after[margin_right..]) {
        (true, true, "") => Some(column(Some("center"))),
        (true, false, "") if width == 1 => Some(column(Some("right"))),
        // The first bar is not the last character, so the side is that of a bar between.
        (true, false, "") => Some(column(Some("center"))),
        (false, true, "") => Some(column(Some("left"))),
        (false, true, "|") if width == 1 => Some(column(None)),
        _ => None,
    }
}
