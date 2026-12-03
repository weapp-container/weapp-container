/// Parse the complete portable expression before evaluating it. Parsing and
/// evaluation are separate so short-circuited branches retain syntax checking
/// without evaluating their values. No function calls or host code execute.
fn evaluate_expression(
    expression: &str,
    context: &EvaluationContext,
) -> Result<Value, MarkupError> {
    let tokens = ExpressionLexer::new(expression).tokenize()?;
    let ast = ExpressionParser::new(tokens).parse()?;
    ast.evaluate(&context.values, 0)?.into_json()
}
const MAX_EXPRESSION_DEPTH: usize = 256;

fn expression_error(offset: usize, message: impl Into<String>) -> MarkupError {
    MarkupError::InvalidSyntax {
        offset,
        message: message.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum ExpressionTokenKind {
    Identifier(String),
    Number(f64),
    String(String),
    Symbol(&'static str),
    End,
}

#[derive(Clone, Debug)]
struct ExpressionToken {
    kind: ExpressionTokenKind,
    offset: usize,
}

struct ExpressionLexer<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> ExpressionLexer<'a> {
    fn new(source: &'a str) -> Self {
        Self { source, offset: 0 }
    }

    fn tokenize(mut self) -> Result<Vec<ExpressionToken>, MarkupError> {
        let mut tokens = Vec::new();
        while let Some(character) = self.peek() {
            if character.is_whitespace() {
                self.advance();
                continue;
            }
            let offset = self.offset;
            let kind = if character == '\'' || character == '"' {
                ExpressionTokenKind::String(self.string(character)?)
            } else if character.is_ascii_digit()
                || (character == '.'
                    && self
                        .source
                        .as_bytes()
                        .get(offset + 1)
                        .is_some_and(u8::is_ascii_digit))
            {
                ExpressionTokenKind::Number(self.number()?)
            } else if is_expression_identifier_start(character) {
                self.advance();
                while self.peek().is_some_and(is_expression_identifier_continue) {
                    self.advance();
                }
                ExpressionTokenKind::Identifier(self.source[offset..self.offset].to_owned())
            } else {
                let rest = &self.source[offset..];
                let symbol = [
                    "===", "!==", "...", "++", "--", "==", "!=", "<=", ">=", "&&", "||", "+", "-",
                    "*", "/", "%", "!", "<", ">", "?", ":", ".", ",", "(", ")", "[", "]", "{", "}",
                ]
                .into_iter()
                .find(|symbol| rest.starts_with(symbol))
                .ok_or_else(|| {
                    expression_error(
                        offset,
                        format!("unsupported WXML expression token: {character}"),
                    )
                })?;
                self.offset += symbol.len();
                ExpressionTokenKind::Symbol(symbol)
            };
            tokens.push(ExpressionToken { kind, offset });
        }
        tokens.push(ExpressionToken {
            kind: ExpressionTokenKind::End,
            offset: self.source.len(),
        });
        Ok(tokens)
    }

    fn peek(&self) -> Option<char> {
        self.source[self.offset..].chars().next()
    }

    fn advance(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.offset += character.len_utf8();
        Some(character)
    }

    fn string(&mut self, quote: char) -> Result<String, MarkupError> {
        let start = self.offset;
        self.advance();
        let mut value = String::new();
        while let Some(character) = self.advance() {
            match character {
                character if character == quote => return Ok(value),
                '\n' | '\r' => {
                    return Err(expression_error(
                        self.offset,
                        "unescaped newline in WXML string",
                    ))
                }
                '\\' => {
                    let escaped = self.advance().ok_or_else(|| {
                        expression_error(start, "unterminated WXML string escape")
                    })?;
                    match escaped {
                        '\n' => {}
                        '\r' => {
                            if self.peek() == Some('\n') {
                                self.advance();
                            }
                        }
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        'b' => value.push('\u{0008}'),
                        'f' => value.push('\u{000c}'),
                        'v' => value.push('\u{000b}'),
                        '0' if !self.peek().is_some_and(|next| next.is_ascii_digit()) => {
                            value.push('\0')
                        }
                        '0'..='9' => {
                            return Err(expression_error(
                                self.offset,
                                "legacy numeric escapes are unsupported in WXML strings",
                            ))
                        }
                        'x' => {
                            let code = self.hex_escape(2)?;
                            value.push(
                                char::from_u32(code)
                                    .expect("two hexadecimal digits form a Unicode scalar"),
                            );
                        }
                        'u' => {
                            let code = if self.peek() == Some('{') {
                                self.advance();
                                let digits = self.offset;
                                while self.peek().is_some_and(|next| next.is_ascii_hexdigit()) {
                                    self.advance();
                                }
                                if digits == self.offset
                                    || self.offset - digits > 6
                                    || self.advance() != Some('}')
                                {
                                    return Err(expression_error(
                                        digits,
                                        "invalid WXML Unicode escape",
                                    ));
                                }
                                u32::from_str_radix(&self.source[digits..self.offset - 1], 16)
                                    .map_err(|_| {
                                        expression_error(digits, "invalid WXML Unicode escape")
                                    })?
                            } else {
                                self.hex_escape(4)?
                            };
                            let code = if (0xd800..=0xdbff).contains(&code) {
                                if !self.source[self.offset..].starts_with("\\u") {
                                    return Err(expression_error(self.offset, "unpaired UTF-16 surrogate cannot be represented in WXML JSON"));
                                }
                                self.offset += 2;
                                let low = self.hex_escape(4)?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return Err(expression_error(
                                        self.offset,
                                        "invalid WXML UTF-16 surrogate pair",
                                    ));
                                }
                                0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00)
                            } else {
                                code
                            };
                            value.push(char::from_u32(code).ok_or_else(|| {
                                expression_error(
                                    self.offset,
                                    "Unicode escape cannot be represented in WXML JSON",
                                )
                            })?);
                        }
                        other => value.push(other),
                    }
                }
                other => value.push(other),
            }
        }
        Err(expression_error(start, "unterminated WXML string"))
    }

    fn hex_escape(&mut self, count: usize) -> Result<u32, MarkupError> {
        let start = self.offset;
        for _ in 0..count {
            if !self
                .peek()
                .is_some_and(|character| character.is_ascii_hexdigit())
            {
                return Err(expression_error(
                    start,
                    "invalid hexadecimal WXML string escape",
                ));
            }
            self.advance();
        }
        u32::from_str_radix(&self.source[start..self.offset], 16)
            .map_err(|_| expression_error(start, "invalid hexadecimal WXML string escape"))
    }

    fn number(&mut self) -> Result<f64, MarkupError> {
        let start = self.offset;
        let rest = &self.source[start..];
        let radix = if rest.starts_with("0x") || rest.starts_with("0X") {
            Some(16)
        } else if rest.starts_with("0b") || rest.starts_with("0B") {
            Some(2)
        } else if rest.starts_with("0o") || rest.starts_with("0O") {
            Some(8)
        } else {
            None
        };
        if let Some(radix) = radix {
            self.offset += 2;
            let digits = self.offset;
            let mut value = 0.0;
            while let Some(digit) = self.peek().and_then(|character| character.to_digit(radix)) {
                self.advance();
                value = value * f64::from(radix) + f64::from(digit);
            }
            if digits == self.offset || self.peek().is_some_and(is_expression_identifier_continue) {
                return Err(expression_error(start, "invalid WXML numeric literal"));
            }
            return Ok(value);
        }
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit())
        {
            self.advance();
        }
        if self.peek() == Some('.') {
            self.advance();
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.advance();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.advance();
            if matches!(self.peek(), Some('+' | '-')) {
                self.advance();
            }
            let digits = self.offset;
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.advance();
            }
            if digits == self.offset {
                return Err(expression_error(start, "invalid WXML numeric exponent"));
            }
        }
        if self.peek().is_some_and(is_expression_identifier_start) {
            return Err(expression_error(start, "invalid WXML numeric literal"));
        }
        self.source[start..self.offset]
            .parse::<f64>()
            .map_err(|_| expression_error(start, "invalid WXML numeric literal"))
    }
}

fn is_expression_identifier_start(character: char) -> bool {
    character == '_' || character == '$' || character.is_alphabetic()
}

fn is_expression_identifier_continue(character: char) -> bool {
    is_expression_identifier_start(character) || character.is_ascii_digit()
}

#[derive(Debug)]
enum ExpressionLiteral {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}

impl ExpressionLiteral {
    fn value<'a>(&self) -> ExpressionValue<'a> {
        match self {
            Self::Undefined => ExpressionValue::Undefined,
            Self::Null => ExpressionValue::Null,
            Self::Bool(value) => ExpressionValue::Bool(*value),
            Self::Number(value) => ExpressionValue::Number(*value),
            Self::String(value) => ExpressionValue::String(value.clone()),
        }
    }
}

#[derive(Debug)]
enum Expression {
    Literal(ExpressionLiteral),
    Variable(String),
    Unary(&'static str, Box<Expression>),
    Binary(&'static str, Box<Expression>, Box<Expression>),
    Conditional(Box<Expression>, Box<Expression>, Box<Expression>),
    Member(Box<Expression>, Box<Expression>),
    Array(Vec<ExpressionArrayEntry>),
    Object(Vec<ExpressionObjectEntry>),
}

#[derive(Debug)]
enum ExpressionArrayEntry {
    Value(Expression),
    Spread(Expression),
    Hole,
}

#[derive(Debug)]
enum ExpressionObjectEntry {
    Value(Expression, Expression),
    Spread(Expression),
}

struct ExpressionParser {
    tokens: Vec<ExpressionToken>,
    cursor: usize,
    depth: usize,
}

impl ExpressionParser {
    fn new(tokens: Vec<ExpressionToken>) -> Self {
        Self {
            tokens,
            cursor: 0,
            depth: 0,
        }
    }

    fn parse(mut self) -> Result<Expression, MarkupError> {
        if self.peek().kind == ExpressionTokenKind::End {
            return Err(expression_error(0, "WXML expression cannot be empty"));
        }
        let expression = self.expression(0)?;
        if self.peek().kind != ExpressionTokenKind::End {
            return Err(expression_error(
                self.peek().offset,
                "unexpected token after WXML expression",
            ));
        }
        Ok(expression)
    }

    fn peek(&self) -> &ExpressionToken {
        &self.tokens[self.cursor]
    }

    fn take(&mut self) -> ExpressionToken {
        let token = self.peek().clone();
        if token.kind != ExpressionTokenKind::End {
            self.cursor += 1;
        }
        token
    }

    fn consume(&mut self, symbol: &str) -> bool {
        if matches!(&self.peek().kind, ExpressionTokenKind::Symbol(value) if *value == symbol) {
            self.take();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, symbol: &str) -> Result<(), MarkupError> {
        if self.consume(symbol) {
            return Ok(());
        }
        let message = if symbol == "]" && self.peek().kind == ExpressionTokenKind::End {
            "unterminated WXML member index".to_owned()
        } else {
            format!("expected '{symbol}' in WXML expression")
        };
        Err(expression_error(self.peek().offset, message))
    }

    fn expression(&mut self, minimum: u8) -> Result<Expression, MarkupError> {
        if self.depth >= MAX_EXPRESSION_DEPTH {
            return Err(expression_error(
                self.peek().offset,
                "WXML expression exceeds the maximum nesting depth",
            ));
        }
        self.depth += 1;
        let result = self.expression_inner(minimum);
        self.depth -= 1;
        result
    }

    fn expression_inner(&mut self, minimum: u8) -> Result<Expression, MarkupError> {
        let token = self.take();
        let mut left = match token.kind {
            ExpressionTokenKind::Identifier(name) => match name.as_str() {
                "true" => Expression::Literal(ExpressionLiteral::Bool(true)),
                "false" => Expression::Literal(ExpressionLiteral::Bool(false)),
                "null" => Expression::Literal(ExpressionLiteral::Null),
                "undefined" => Expression::Literal(ExpressionLiteral::Undefined),
                _ => Expression::Variable(name),
            },
            ExpressionTokenKind::Number(value) => {
                Expression::Literal(ExpressionLiteral::Number(value))
            }
            ExpressionTokenKind::String(value) => {
                Expression::Literal(ExpressionLiteral::String(value))
            }
            ExpressionTokenKind::Symbol("(") => {
                let expression = self.expression(0)?;
                self.expect(")")?;
                expression
            }
            ExpressionTokenKind::Symbol("[") => self.array()?,
            ExpressionTokenKind::Symbol("{") => self.object()?,
            ExpressionTokenKind::Symbol(operator @ ("!" | "+" | "-")) => {
                Expression::Unary(operator, Box::new(self.expression(9)?))
            }
            _ => {
                return Err(expression_error(
                    token.offset,
                    "expected a WXML expression operand",
                ))
            }
        };
        loop {
            if self.consume(".") {
                let member = self.take();
                let ExpressionTokenKind::Identifier(name) = member.kind else {
                    return Err(expression_error(
                        member.offset,
                        "WXML member name cannot be empty",
                    ));
                };
                left = Expression::Member(
                    Box::new(left),
                    Box::new(Expression::Literal(ExpressionLiteral::String(name))),
                );
                continue;
            }
            if self.consume("[") {
                if self.peek().kind == ExpressionTokenKind::Symbol("]") {
                    return Err(expression_error(
                        self.peek().offset,
                        "WXML member index cannot be empty",
                    ));
                }
                let key = self.expression(0)?;
                self.expect("]")?;
                left = Expression::Member(Box::new(left), Box::new(key));
                continue;
            }
            if self.peek().kind == ExpressionTokenKind::Symbol("(") {
                return Err(expression_error(
                    self.peek().offset,
                    "function calls are unsupported in portable WXML expressions",
                ));
            }
            if minimum <= 1 && self.consume("?") {
                let consequent = self.expression(0)?;
                self.expect(":")?;
                let alternate = self.expression(1)?;
                left = Expression::Conditional(
                    Box::new(left),
                    Box::new(consequent),
                    Box::new(alternate),
                );
                continue;
            }
            let ExpressionTokenKind::Symbol(operator) = self.peek().kind else {
                break;
            };
            let precedence = match operator {
                "||" => 2,
                "&&" => 3,
                "==" | "!=" | "===" | "!==" => 4,
                "<" | "<=" | ">" | ">=" => 5,
                "+" | "-" => 6,
                "*" | "/" | "%" => 7,
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            self.take();
            let right = self.expression(precedence + 1)?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn array(&mut self) -> Result<Expression, MarkupError> {
        let mut entries = Vec::new();
        while !self.consume("]") {
            if self.consume(",") {
                entries.push(ExpressionArrayEntry::Hole);
                continue;
            }
            entries.push(if self.consume("...") {
                ExpressionArrayEntry::Spread(self.expression(0)?)
            } else {
                ExpressionArrayEntry::Value(self.expression(0)?)
            });
            if self.consume("]") {
                break;
            }
            self.expect(",")?;
        }
        Ok(Expression::Array(entries))
    }

    fn object(&mut self) -> Result<Expression, MarkupError> {
        let mut entries = Vec::new();
        while !self.consume("}") {
            if self.consume("...") {
                entries.push(ExpressionObjectEntry::Spread(self.expression(0)?));
            } else if self.consume("[") {
                let key = self.expression(0)?;
                self.expect("]")?;
                self.expect(":")?;
                entries.push(ExpressionObjectEntry::Value(key, self.expression(0)?));
            } else {
                let token = self.take();
                let (name, shorthand) = match token.kind {
                    ExpressionTokenKind::Identifier(name) => (name, true),
                    ExpressionTokenKind::String(name) => (name, false),
                    ExpressionTokenKind::Number(value) => (expression_number_string(value), false),
                    _ => {
                        return Err(expression_error(
                            token.offset,
                            "invalid WXML object property name",
                        ))
                    }
                };
                let value = if self.consume(":") {
                    self.expression(0)?
                } else if shorthand
                    && !matches!(name.as_str(), "true" | "false" | "null" | "undefined")
                {
                    Expression::Variable(name.clone())
                } else {
                    return Err(expression_error(
                        self.peek().offset,
                        "WXML object property requires ':'",
                    ));
                };
                entries.push(ExpressionObjectEntry::Value(
                    Expression::Literal(ExpressionLiteral::String(name)),
                    value,
                ));
            }
            if self.consume("}") {
                break;
            }
            self.expect(",")?;
        }
        Ok(Expression::Object(entries))
    }
}
