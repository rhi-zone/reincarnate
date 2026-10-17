//! Lexer for Harlowe expressions inside `(macro: ...)` argument positions.
//!
//! Much simpler than SugarCube's lexer — no JS template literals or `<<>>`
//! nesting. Handles Harlowe's keyword operators (`is`, `is not`, `contains`,
//! `is in`, `to`, `and`, `or`, `not`), variables (`$x`, `_x`), numbers,
//! strings, time literals (`2s`, `500ms`), and basic punctuation.

use super::ast::Span;

/// A single token in a Harlowe expression.
#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Token types for Harlowe expressions.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Number(f64),
    String(String),
    Ident(String),

    // Variables
    /// `$name`
    StoryVar(String),
    /// `_name`
    TempVar(String),

    // Keywords (operators)
    Is,
    IsNot,
    IsIn,
    IsNotIn,
    /// `is a TYPE` / `is an TYPE` — type-check operator
    IsA,
    /// `is not a TYPE` / `is not an TYPE` — negated type-check operator
    IsNotA,
    Contains,
    And,
    Or,
    Not,
    To,
    True,
    False,
    It,
    /// `each` — lambda binder in `(for:)` loops
    Each,
    /// `where` — filter clause in lambda expressions
    Where,
    /// `...` — spread operator (expands iterables in `(for:)` args)
    Ellipsis,
    /// `?` — hook selector prefix in `?name` expressions
    QuestionMark,

    // Punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Lt,
    Gt,
    Lte,
    Gte,
    LParen,
    RParen,
    Comma,
    Colon,
    Apostrophe, // `'s` possessive

    // Time literal
    TimeLiteral(f64), // value in seconds

    /// `[hook content]` — hook literal used as a macro argument (e.g. `(prompt: [label], "default")`).
    /// The inner text is the raw passage content; coerced to a string when used as a string arg.
    HookLit(String),

    // Special
    Eof,
    Error(String),
}

/// Lexer for Harlowe expression arguments.
pub struct ExprLexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pub pos: usize,
    pub base_offset: usize,
}

impl<'a> ExprLexer<'a> {
    pub fn new(input: &'a str, base_offset: usize) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            base_offset,
        }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> u8 {
        let b = self.bytes[self.pos];
        self.pos += 1;
        b
    }

    fn skip_whitespace(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    /// At the current position (after whitespace has been skipped), attempt to
    /// consume the article `a` or `an` (not followed by an alphanumeric), returning
    /// the given `kind` on success.  Returns `None` without advancing `self.pos`
    /// if neither article is present.
    fn try_lex_is_a_article(&mut self, kind: TokenKind) -> Option<TokenKind> {
        // "an" must be checked before "a" since "an" starts with "a".
        if self.pos + 2 <= self.bytes.len() && &self.input[self.pos..self.pos + 2] == "an" {
            let after = self.pos + 2;
            if after >= self.bytes.len() || !self.bytes[after].is_ascii_alphanumeric() {
                self.pos = after;
                return Some(kind);
            }
        }
        if self.pos < self.bytes.len() && &self.input[self.pos..self.pos + 1] == "a" {
            let after = self.pos + 1;
            if after >= self.bytes.len() || !self.bytes[after].is_ascii_alphanumeric() {
                self.pos = after;
                return Some(kind);
            }
        }
        None
    }

    fn span(&self, start: usize) -> Span {
        Span::new(self.base_offset + start, self.base_offset + self.pos)
    }

    /// Scan a property-name word from the current position, skipping leading whitespace.
    /// Captures `[a-zA-Z0-9_-]+` as a single string — the entire compound property name
    /// (e.g. `2ndlast`, `1stto4th`, `lasttolast`) without normal tokenization.
    /// Returns `None` if the next non-whitespace character is not a word character.
    pub fn scan_word(&mut self) -> Option<(String, Span)> {
        self.skip_whitespace();
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos > start {
            Some((self.input[start..self.pos].to_string(), self.span(start)))
        } else {
            None
        }
    }

    /// For `(macro:)` parsing: scan from the current position through the args
    /// (everything up to the matching `)`) collecting `_varname` param names and the
    /// `[CodeHook]` body. Returns `(param_names, hook_source)`.
    ///
    /// Harlowe's `(macro:)` syntax: `(macro: type-name _param, type-name _param, [CodeHook])`
    /// where:
    /// - type annotation and temp-var name have no comma between them
    /// - parameters are comma-separated
    /// - `[CodeHook]` is the LAST argument inside the parens (not a hook after `)`)
    ///
    /// Normal expression parsing fails because `parse_expr` consumes the type ident and
    /// stops before `_param`, and `[CodeHook]` is not a recognized token. This scanner
    /// works at the byte level.
    pub fn extract_macro_definition(&mut self) -> (Vec<String>, Option<String>) {
        let mut params: Vec<String> = Vec::new();
        let mut hook_source: Option<String> = None;
        let mut paren_depth = 0usize;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'(' => {
                    paren_depth += 1;
                    self.pos += 1;
                }
                b')' if paren_depth == 0 => {
                    self.pos += 1; // consume `)`
                    break;
                }
                b')' => {
                    paren_depth -= 1;
                    self.pos += 1;
                }
                b'[' if paren_depth == 0 => {
                    // `[CodeHook]` is the last argument of (macro:) — extract body text.
                    // After extraction, skip whitespace/nothing until the closing `)`.
                    hook_source = self.extract_hook_body(); // pos is at `[`
                                                            // Skip to and consume the closing `)` of (macro:...)
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != b')' {
                        self.pos += 1;
                    }
                    if self.pos < self.bytes.len() {
                        self.pos += 1; // consume `)`
                    }
                    break;
                }
                b'[' => {
                    // `[...]` inside nested parens — scan through balanced brackets.
                    self.pos += 1;
                    let mut bracket_depth = 1usize;
                    while self.pos < self.bytes.len() && bracket_depth > 0 {
                        match self.bytes[self.pos] {
                            b'[' => {
                                bracket_depth += 1;
                                self.pos += 1;
                            }
                            b']' => {
                                bracket_depth -= 1;
                                self.pos += 1;
                            }
                            _ => {
                                self.pos += 1;
                            }
                        }
                    }
                }
                b'_' => {
                    // Potential TempVar: `_identifier`
                    let name_start = self.pos + 1; // skip `_`
                    let mut i = name_start;
                    while i < self.bytes.len()
                        && (self.bytes[i].is_ascii_alphanumeric() || self.bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    if i > name_start {
                        params.push(self.input[name_start..i].to_string());
                        self.pos = i;
                    } else {
                        self.pos += 1;
                    }
                }
                b'"' => {
                    self.pos += 1; // skip `"`
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != b'"' {
                        if self.bytes[self.pos] == b'\\' {
                            self.pos += 1;
                        }
                        self.pos += 1;
                    }
                    if self.pos < self.bytes.len() {
                        self.pos += 1; // skip closing `"`
                    }
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        // If no [body] was found inside the parens, try for a hook attached after `)`.
        // This handles the alternative form `(macro: params)[body]` (hook outside parens).
        if hook_source.is_none() {
            hook_source = self.extract_hook_body();
        }
        (params, hook_source)
    }

    /// Check if a `[hook_body]` follows at the current position (after optional whitespace).
    /// If so, consume the entire `[...]` (including brackets) and return the body text.
    /// Returns `None` if the next non-whitespace character is not `[`.
    ///
    /// Used by `try_parse_inline_macro` to capture the body of `(macro:)[body]` when the
    /// macro definition appears in expression position (e.g. as the RHS of a `(set:)` arg).
    pub fn extract_hook_body(&mut self) -> Option<String> {
        self.skip_whitespace();
        if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'[' {
            return None;
        }
        self.pos += 1; // consume `[`
        let body_start = self.pos;
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            match self.bytes[self.pos] {
                b'[' => {
                    depth += 1;
                    self.pos += 1;
                }
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break; // stop before consuming `]`
                    }
                    self.pos += 1;
                }
                b'"' => {
                    self.pos += 1; // skip `"`
                    while self.pos < self.bytes.len() && self.bytes[self.pos] != b'"' {
                        if self.bytes[self.pos] == b'\\' {
                            self.pos += 1;
                        }
                        self.pos += 1;
                    }
                    if self.pos < self.bytes.len() {
                        self.pos += 1; // skip closing `"`
                    }
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        let body = self.input[body_start..self.pos].to_string();
        if self.pos < self.bytes.len() {
            self.pos += 1; // consume `]`
        }
        Some(body)
    }

    /// Peek at the next token without consuming it.
    pub fn peek_token(&mut self) -> Token {
        let saved = self.pos;
        let tok = self.next_token();
        self.pos = saved;
        tok
    }

    /// Consume and return the next token.
    pub fn next_token(&mut self) -> Token {
        self.skip_whitespace();

        if self.at_end() {
            return Token {
                kind: TokenKind::Eof,
                span: self.span(self.pos),
            };
        }

        let start = self.pos;

        match self.peek().unwrap() {
            b'$' => self.lex_story_var(start),
            b'_' if self.peek_at(1).is_some_and(|c| c.is_ascii_alphanumeric()) => {
                self.lex_temp_var(start)
            }
            b'"' => self.lex_string(start),
            b'\'' => {
                // Harlowe possessive operator: `'s` followed by whitespace (`'s 1st`, `'s name`).
                // This matches Harlowe's regex: /^(?:'s\s+)/i — requires at least one whitespace.
                // Any other `'...` starts a single-quoted string literal (`'hello'`).
                if self.peek_at(1) == Some(b's')
                    && self.peek_at(2).is_some_and(|c| c.is_ascii_whitespace())
                {
                    self.pos += 2; // consume `'s`
                    Token {
                        kind: TokenKind::Apostrophe,
                        span: self.span(start),
                    }
                } else {
                    self.lex_string(start)
                }
            }
            b'0'..=b'9' => self.lex_number(start),
            b'+' => {
                self.advance();
                Token {
                    kind: TokenKind::Plus,
                    span: self.span(start),
                }
            }
            b'-' => {
                // Could be negative number or minus operator
                if self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) {
                    // Check if previous meaningful token suggests this is unary
                    // For simplicity, always treat as minus operator and let parser handle
                    self.advance();
                    Token {
                        kind: TokenKind::Minus,
                        span: self.span(start),
                    }
                } else {
                    self.advance();
                    Token {
                        kind: TokenKind::Minus,
                        span: self.span(start),
                    }
                }
            }
            b'*' => {
                self.advance();
                Token {
                    kind: TokenKind::Star,
                    span: self.span(start),
                }
            }
            b'/' => {
                self.advance();
                Token {
                    kind: TokenKind::Slash,
                    span: self.span(start),
                }
            }
            b'%' => {
                self.advance();
                Token {
                    kind: TokenKind::Percent,
                    span: self.span(start),
                }
            }
            b'<' => {
                self.advance();
                if self.peek() == Some(b'=') {
                    self.advance();
                    Token {
                        kind: TokenKind::Lte,
                        span: self.span(start),
                    }
                } else {
                    Token {
                        kind: TokenKind::Lt,
                        span: self.span(start),
                    }
                }
            }
            b'>' => {
                self.advance();
                if self.peek() == Some(b'=') {
                    self.advance();
                    Token {
                        kind: TokenKind::Gte,
                        span: self.span(start),
                    }
                } else {
                    Token {
                        kind: TokenKind::Gt,
                        span: self.span(start),
                    }
                }
            }
            b'(' => {
                self.advance();
                Token {
                    kind: TokenKind::LParen,
                    span: self.span(start),
                }
            }
            b')' => {
                self.advance();
                Token {
                    kind: TokenKind::RParen,
                    span: self.span(start),
                }
            }
            b',' => {
                self.advance();
                Token {
                    kind: TokenKind::Comma,
                    span: self.span(start),
                }
            }
            b':' => {
                self.advance();
                Token {
                    kind: TokenKind::Colon,
                    span: self.span(start),
                }
            }
            b'?' => {
                self.advance();
                Token {
                    kind: TokenKind::QuestionMark,
                    span: self.span(start),
                }
            }
            b'#' => self.lex_color_hash(start),
            b'.' => {
                // Check for `...` (ellipsis / spread).
                // self.pos is at the first dot (not yet consumed), so check
                // pos+1 and pos+2 for the second and third dots.
                if self.pos + 2 < self.bytes.len()
                    && self.bytes[self.pos + 1] == b'.'
                    && self.bytes[self.pos + 2] == b'.'
                {
                    self.pos += 3; // consume all three dots
                    Token {
                        kind: TokenKind::Ellipsis,
                        span: self.span(start),
                    }
                } else {
                    self.advance();
                    Token {
                        kind: TokenKind::Error("unexpected '.'".to_string()),
                        span: self.span(start),
                    }
                }
            }
            b'[' => self.lex_hook_lit(start),
            c if c.is_ascii_alphabetic() => self.lex_ident_or_keyword(start),
            _ => {
                self.advance();
                Token {
                    kind: TokenKind::Error(format!(
                        "unexpected character '{}'",
                        self.input[start..self.pos].chars().next().unwrap_or('?')
                    )),
                    span: self.span(start),
                }
            }
        }
    }

    /// Lex a `[hook content]` literal in expression position.
    /// Scans to the matching `]` (tracking nested `[...]` depth).
    /// The inner text is returned as a `HookLit` token so the expression parser
    /// can treat it as a string-coercible value (e.g. for `(prompt: [label], "")`).
    fn lex_hook_lit(&mut self, start: usize) -> Token {
        self.advance(); // skip opening `[`
        let text_start = self.pos;
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            match self.bytes[self.pos] {
                b'[' => {
                    depth += 1;
                    self.pos += 1;
                }
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    self.pos += 1;
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        let text = self.input[text_start..self.pos].to_string();
        if self.pos < self.bytes.len() {
            self.pos += 1; // skip closing `]`
        }
        Token {
            kind: TokenKind::HookLit(text),
            span: self.span(start),
        }
    }

    fn lex_story_var(&mut self, start: usize) -> Token {
        self.advance(); // skip $
        let name_start = self.pos;
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
        {
            self.pos += 1;
        }
        let name = self.input[name_start..self.pos].to_string();
        Token {
            kind: TokenKind::StoryVar(name),
            span: self.span(start),
        }
    }

    fn lex_temp_var(&mut self, start: usize) -> Token {
        self.advance(); // skip _
        let name_start = self.pos;
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
        {
            self.pos += 1;
        }
        let name = self.input[name_start..self.pos].to_string();
        Token {
            kind: TokenKind::TempVar(name),
            span: self.span(start),
        }
    }

    fn lex_string(&mut self, start: usize) -> Token {
        let quote = self.advance();
        let mut value = String::new();
        while !self.at_end() {
            let c = self.advance();
            if c == quote {
                return Token {
                    kind: TokenKind::String(value),
                    span: self.span(start),
                };
            }
            if c == b'\\' && !self.at_end() {
                let esc = self.advance();
                match esc {
                    b'n' => value.push('\n'),
                    b't' => value.push('\t'),
                    b'\\' => value.push('\\'),
                    b'\'' => value.push('\''),
                    b'"' => value.push('"'),
                    _ => {
                        value.push('\\');
                        value.push(esc as char);
                    }
                }
            } else {
                value.push(c as char);
            }
        }
        Token {
            kind: TokenKind::Error("unterminated string".to_string()),
            span: self.span(start),
        }
    }

    fn lex_number(&mut self, start: usize) -> Token {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        // Decimal part
        if self.pos < self.bytes.len()
            && self.bytes[self.pos] == b'.'
            && self.pos + 1 < self.bytes.len()
            && self.bytes[self.pos + 1].is_ascii_digit()
        {
            self.pos += 1; // skip .
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        let num_str = &self.input[start..self.pos];
        let Ok(value) = num_str.parse::<f64>() else {
            return Token {
                kind: TokenKind::Error(format!("invalid number: {num_str}")),
                span: self.span(start),
            };
        };

        // Check for time suffix: `s` or `ms`
        if self.pos < self.bytes.len() {
            if self.bytes[self.pos] == b'm'
                && self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos + 1] == b's'
            {
                self.pos += 2;
                return Token {
                    kind: TokenKind::TimeLiteral(value / 1000.0),
                    span: self.span(start),
                };
            }
            if self.bytes[self.pos] == b's'
                && (self.pos + 1 >= self.bytes.len()
                    || !self.bytes[self.pos + 1].is_ascii_alphabetic())
            {
                self.pos += 1;
                return Token {
                    kind: TokenKind::TimeLiteral(value),
                    span: self.span(start),
                };
            }
        }

        // Check for ordinal suffix: `st`, `nd`, `rd`, `th`
        if self.pos + 1 < self.bytes.len() {
            let a = self.bytes[self.pos];
            let b = self.bytes[self.pos + 1];
            if (a == b's' && b == b't')
                || (a == b'n' && b == b'd')
                || (a == b'r' && b == b'd')
                || (a == b't' && b == b'h')
            {
                // Only if not followed by more alpha (so `1stand` doesn't match)
                if self.pos + 2 >= self.bytes.len()
                    || !self.bytes[self.pos + 2].is_ascii_alphabetic()
                {
                    // Return as number; the parser will handle ordinal context
                    // Actually, store it specially via Ident so parser knows
                    let ordinal_str = format!("{}{}{}", num_str, a as char, b as char);
                    self.pos += 2;
                    return Token {
                        kind: TokenKind::Ident(ordinal_str),
                        span: self.span(start),
                    };
                }
            }
        }

        Token {
            kind: TokenKind::Number(value),
            span: self.span(start),
        }
    }

    fn lex_color_hash(&mut self, start: usize) -> Token {
        self.advance(); // skip #
        let hex_start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_hexdigit() {
            self.pos += 1;
        }
        let hex = &self.input[hex_start..self.pos];
        if hex.len() == 3 || hex.len() == 6 {
            Token {
                kind: TokenKind::String(format!("#{hex}")),
                span: self.span(start),
            }
        } else {
            Token {
                kind: TokenKind::Error(format!("invalid hex color: #{hex}")),
                span: self.span(start),
            }
        }
    }

    fn lex_ident_or_keyword(&mut self, start: usize) -> Token {
        while self.pos < self.bytes.len()
            && (self.bytes[self.pos].is_ascii_alphanumeric()
                || self.bytes[self.pos] == b'_'
                || self.bytes[self.pos] == b'-')
        {
            self.pos += 1;
        }
        let word = &self.input[start..self.pos];
        let kind = match word {
            "is" => {
                // Check for "is not", "is in", "is a", "is an" (with whitespace)
                let saved = self.pos;
                self.skip_whitespace();
                if self.pos + 3 <= self.bytes.len() && &self.input[self.pos..self.pos + 3] == "not"
                {
                    let after_not = self.pos + 3;
                    if after_not >= self.bytes.len()
                        || !self.bytes[after_not].is_ascii_alphanumeric()
                    {
                        self.pos = after_not;
                        // Check for "is not in", "is not a", "is not an"
                        let saved_after_not = self.pos;
                        self.skip_whitespace();
                        if self.pos + 2 <= self.bytes.len()
                            && &self.input[self.pos..self.pos + 2] == "in"
                        {
                            let after_in = self.pos + 2;
                            if after_in >= self.bytes.len()
                                || !self.bytes[after_in].is_ascii_alphanumeric()
                            {
                                self.pos = after_in;
                                TokenKind::IsNotIn
                            } else {
                                self.pos = saved_after_not;
                                TokenKind::IsNot
                            }
                        } else if let Some(kind) = self.try_lex_is_a_article(TokenKind::IsNotA) {
                            kind
                        } else {
                            self.pos = saved_after_not;
                            TokenKind::IsNot
                        }
                    } else {
                        self.pos = saved;
                        TokenKind::Is
                    }
                } else if self.pos + 2 <= self.bytes.len()
                    && &self.input[self.pos..self.pos + 2] == "in"
                {
                    let after_in = self.pos + 2;
                    if after_in >= self.bytes.len() || !self.bytes[after_in].is_ascii_alphanumeric()
                    {
                        self.pos = after_in;
                        TokenKind::IsIn
                    } else {
                        self.pos = saved;
                        TokenKind::Is
                    }
                } else if let Some(kind) = self.try_lex_is_a_article(TokenKind::IsA) {
                    kind
                } else {
                    self.pos = saved;
                    TokenKind::Is
                }
            }
            "contains" => TokenKind::Contains,
            "and" => TokenKind::And,
            "or" => TokenKind::Or,
            "not" => TokenKind::Not,
            "to" => TokenKind::To,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "it" => TokenKind::It,
            "each" => TokenKind::Each,
            "where" => TokenKind::Where,
            "last" => TokenKind::Ident("last".to_string()),
            "length" => TokenKind::Ident("length".to_string()),
            _ => TokenKind::Ident(word.to_string()),
        };

        // Check for `'s` possessive after identifiers/variables
        // (handled at parser level rather than lexer level)

        Token {
            kind,
            span: self.span(start),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex_all(input: &str) -> Vec<TokenKind> {
        let mut lexer = ExprLexer::new(input, 0);
        let mut tokens = Vec::new();
        loop {
            let tok = lexer.next_token();
            if tok.kind == TokenKind::Eof {
                break;
            }
            tokens.push(tok.kind);
        }
        tokens
    }

    #[test]
    fn test_simple_set() {
        let tokens = lex_all("$location to \"the plaza\"");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("location".to_string()),
                TokenKind::To,
                TokenKind::String("the plaza".to_string()),
            ]
        );
    }

    #[test]
    fn test_is_not() {
        let tokens = lex_all("$event3First is not 0");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("event3First".to_string()),
                TokenKind::IsNot,
                TokenKind::Number(0.0),
            ]
        );
    }

    #[test]
    fn test_is_in() {
        let tokens = lex_all("\"x\" is in $arr");
        assert_eq!(
            tokens,
            vec![
                TokenKind::String("x".to_string()),
                TokenKind::IsIn,
                TokenKind::StoryVar("arr".to_string()),
            ]
        );
    }

    #[test]
    fn test_is_not_in() {
        let tokens = lex_all("\"x\" is not in $arr");
        assert_eq!(
            tokens,
            vec![
                TokenKind::String("x".to_string()),
                TokenKind::IsNotIn,
                TokenKind::StoryVar("arr".to_string()),
            ]
        );
        // "is not" (without "in") still produces IsNot
        let tokens2 = lex_all("$x is not 0");
        assert_eq!(
            tokens2,
            vec![
                TokenKind::StoryVar("x".to_string()),
                TokenKind::IsNot,
                TokenKind::Number(0.0),
            ]
        );
    }

    #[test]
    fn test_compound_expr() {
        let tokens = lex_all("$x + 1");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("x".to_string()),
                TokenKind::Plus,
                TokenKind::Number(1.0),
            ]
        );
    }

    #[test]
    fn test_time_literal() {
        let tokens = lex_all("2s");
        assert_eq!(tokens, vec![TokenKind::TimeLiteral(2.0)]);

        let tokens = lex_all("500ms");
        assert_eq!(tokens, vec![TokenKind::TimeLiteral(0.5)]);
    }

    #[test]
    fn test_boolean_and_it() {
        let tokens = lex_all("true and it");
        assert_eq!(tokens, vec![TokenKind::True, TokenKind::And, TokenKind::It]);
    }

    #[test]
    fn test_comparison() {
        let tokens = lex_all("$x <= 5");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("x".to_string()),
                TokenKind::Lte,
                TokenKind::Number(5.0),
            ]
        );
    }

    #[test]
    fn test_color_hash() {
        let tokens = lex_all("#FF00FF");
        assert_eq!(tokens, vec![TokenKind::String("#FF00FF".to_string())]);
    }

    #[test]
    fn test_or_with_string() {
        let tokens = lex_all("$recover is 0 or \"\"");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("recover".to_string()),
                TokenKind::Is,
                TokenKind::Number(0.0),
                TokenKind::Or,
                TokenKind::String("".to_string()),
            ]
        );
    }

    #[test]
    fn test_possessive_apostrophe() {
        // `'s ` followed by whitespace → Apostrophe token
        let tokens = lex_all("$arr's 1st");
        assert_eq!(
            tokens,
            vec![
                TokenKind::StoryVar("arr".to_string()),
                TokenKind::Apostrophe,
                TokenKind::Ident("1st".to_string()),
            ]
        );
    }

    #[test]
    fn test_single_quoted_string() {
        // `'hello'` — single-quoted string, not possessive
        let tokens = lex_all("'hello'");
        assert_eq!(tokens, vec![TokenKind::String("hello".to_string())]);
    }

    #[test]
    fn test_string_starting_with_s_not_possessive() {
        // `'stop'` — `'s` not followed by whitespace → string
        let tokens = lex_all("'stop'");
        assert_eq!(tokens, vec![TokenKind::String("stop".to_string())]);
    }

    #[test]
    fn test_ordinal() {
        let tokens = lex_all("1st");
        assert_eq!(tokens, vec![TokenKind::Ident("1st".to_string())]);
    }

    #[test]
    fn test_temp_var() {
        let tokens = lex_all("_item");
        assert_eq!(tokens, vec![TokenKind::TempVar("item".to_string())]);
    }

    #[test]
    fn test_nested_parens() {
        let tokens = lex_all("(saved-games:) contains \"Slot A\"");
        assert_eq!(
            tokens,
            vec![
                TokenKind::LParen,
                TokenKind::Ident("saved-games".to_string()),
                TokenKind::Colon,
                TokenKind::RParen,
                TokenKind::Contains,
                TokenKind::String("Slot A".to_string()),
            ]
        );
    }
}
