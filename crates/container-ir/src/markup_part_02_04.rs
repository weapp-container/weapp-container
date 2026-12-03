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

/// Preserve missing values and object identity until the portable JSON boundary.
/// Page data stays borrowed: evaluating one binding must not copy the entire
/// page snapshot (or a large collection just to read one indexed member).
#[derive(Clone, Debug)]
enum ExpressionValue<'a> {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Json(&'a Value),
    Array(std::rc::Rc<Vec<ExpressionValue<'a>>>),
    Object(std::rc::Rc<BTreeMap<String, ExpressionValue<'a>>>),
}

impl<'a> ExpressionValue<'a> {
    fn from_json(value: &'a Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(value) => Self::Number(value.as_f64().unwrap_or(f64::NAN)),
            Value::String(value) => Self::String(value.clone()),
            Value::Array(_) | Value::Object(_) => Self::Json(value),
        }
    }

    fn into_json(self) -> Result<Value, MarkupError> {
        Ok(match self {
            Self::Undefined | Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(value),
            Self::Number(value) => {
                Value::Number(serde_json::Number::from_f64(value).ok_or_else(|| {
                    expression_error(
                        0,
                        "non-finite WXML expression result cannot be represented in JSON",
                    )
                })?)
            }
            Self::String(value) => Value::String(value),
            Self::Json(value) => value.clone(),
            Self::Array(values) => Value::Array(
                values
                    .iter()
                    .cloned()
                    .map(Self::into_json)
                    .collect::<Result<_, _>>()?,
            ),
            Self::Object(values) => Value::Object(
                values
                    .iter()
                    .filter(|(_, value)| !matches!(value, Self::Undefined))
                    .map(|(key, value)| Ok((key.clone(), value.clone().into_json()?)))
                    .collect::<Result<_, MarkupError>>()?,
            ),
        })
    }

    fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::String(value) => !value.is_empty(),
            Self::Json(_) | Self::Array(_) | Self::Object(_) => true,
        }
    }

    fn primitive(&self) -> Self {
        match self {
            Self::Json(_) | Self::Array(_) | Self::Object(_) => Self::String(self.string()),
            _ => self.clone(),
        }
    }

    fn string(&self) -> String {
        match self {
            Self::Undefined => "undefined".into(),
            Self::Null => "null".into(),
            Self::Bool(value) => value.to_string(),
            Self::Number(value) => expression_number_string(*value),
            Self::String(value) => value.clone(),
            Self::Json(Value::Array(values)) => values
                .iter()
                .map(|value| Self::from_json(value).array_element_string())
                .collect::<Vec<_>>()
                .join(","),
            Self::Json(_) | Self::Object(_) => "[object Object]".into(),
            Self::Array(values) => values
                .iter()
                .map(Self::array_element_string)
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    fn array_element_string(&self) -> String {
        if matches!(self, Self::Undefined | Self::Null) {
            String::new()
        } else {
            self.string()
        }
    }

    fn number(&self) -> f64 {
        match self {
            Self::Undefined => f64::NAN,
            Self::Null => 0.0,
            Self::Bool(value) => {
                if *value {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Number(value) => *value,
            Self::String(value) => expression_string_number(value),
            Self::Json(_) | Self::Array(_) | Self::Object(_) => self.primitive().number(),
        }
    }

    fn strict_equal(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Number(left), Self::Number(right)) => left == right,
            (Self::String(left), Self::String(right)) => left == right,
            (Self::Json(left), Self::Json(right)) => std::ptr::eq(*left, *right),
            (Self::Array(left), Self::Array(right)) => std::rc::Rc::ptr_eq(left, right),
            (Self::Object(left), Self::Object(right)) => std::rc::Rc::ptr_eq(left, right),
            _ => false,
        }
    }

    fn abstract_equal(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Undefined) | (Self::Undefined, Self::Null) => true,
            (Self::Number(_), Self::String(_)) | (Self::String(_), Self::Number(_)) => {
                self.number() == other.number()
            }
            (Self::Bool(_), _) => Self::Number(self.number()).abstract_equal(other),
            (_, Self::Bool(_)) => self.abstract_equal(&Self::Number(other.number())),
            (
                Self::Json(_) | Self::Array(_) | Self::Object(_),
                Self::String(_) | Self::Number(_),
            ) => self.primitive().abstract_equal(other),
            (
                Self::String(_) | Self::Number(_),
                Self::Json(_) | Self::Array(_) | Self::Object(_),
            ) => self.abstract_equal(&other.primitive()),
            _ => self.strict_equal(other),
        }
    }

    fn member(&self, key: &str) -> Result<Self, MarkupError> {
        Ok(match self {
            Self::Json(value) => match *value {
                Value::Object(values) => values
                    .get(key)
                    .map(Self::from_json)
                    .unwrap_or(Self::Undefined),
                Value::Array(values) if key == "length" => Self::Number(values.len() as f64),
                Value::Array(values) => expression_array_index(key)
                    .and_then(|index| values.get(index))
                    .map(Self::from_json)
                    .unwrap_or(Self::Undefined),
                _ => unreachable!("only JSON objects and arrays stay borrowed"),
            },
            Self::Object(values) => values.get(key).cloned().unwrap_or(Self::Undefined),
            Self::Array(values) if key == "length" => Self::Number(values.len() as f64),
            Self::Array(values) => expression_array_index(key)
                .and_then(|index| values.get(index))
                .cloned()
                .unwrap_or(Self::Undefined),
            Self::String(value) if key == "length" => {
                Self::Number(value.encode_utf16().count() as f64)
            }
            Self::String(value) => {
                if let Some(unit) =
                    expression_array_index(key).and_then(|index| value.encode_utf16().nth(index))
                {
                    let character = char::from_u32(u32::from(unit)).ok_or_else(|| {
                        expression_error(
                            0,
                            "UTF-16 surrogate index cannot be represented in WXML JSON",
                        )
                    })?;
                    Self::String(character.to_string())
                } else {
                    Self::Undefined
                }
            }
            _ => Self::Undefined,
        })
    }
}

fn expression_array_index(key: &str) -> Option<usize> {
    let index = key.parse::<u32>().ok()?;
    (index != u32::MAX && index.to_string() == key).then_some(index as usize)
}

fn expression_number_string(number: f64) -> String {
    if number == 0.0 {
        return "0".into();
    }
    if number.is_nan() {
        return "NaN".into();
    }
    if number == f64::INFINITY {
        return "Infinity".into();
    }
    if number == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    if number.abs() >= 1e21 || number.abs() < 1e-6 {
        let scientific = format!("{number:e}");
        if let Some((coefficient, exponent)) = scientific.split_once('e') {
            let exponent = exponent.parse::<i32>().unwrap_or(0);
            return format!(
                "{coefficient}e{}{exponent}",
                if exponent >= 0 { "+" } else { "" }
            );
        }
    }
    number.to_string()
}

fn expression_string_number(source: &str) -> f64 {
    let source =
        source.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}');
    if source.is_empty() {
        return 0.0;
    }
    if matches!(source, "Infinity" | "+Infinity") {
        return f64::INFINITY;
    }
    if source == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    let radix = if source.starts_with("0x") || source.starts_with("0X") {
        Some(16)
    } else if source.starts_with("0b") || source.starts_with("0B") {
        Some(2)
    } else if source.starts_with("0o") || source.starts_with("0O") {
        Some(8)
    } else {
        None
    };
    if let Some(radix) = radix {
        if source.len() == 2 {
            return f64::NAN;
        }
        return source[2..]
            .chars()
            .try_fold(0.0, |value, character| {
                character
                    .to_digit(radix)
                    .map(|digit| value * f64::from(radix) + f64::from(digit))
            })
            .unwrap_or(f64::NAN);
    }
    // Rust also accepts inf/-inf, which are not JavaScript numeric strings.
    if source
        .chars()
        .any(|character| character.is_alphabetic() && character != 'e' && character != 'E')
    {
        return f64::NAN;
    }
    source.parse().unwrap_or(f64::NAN)
}

impl Expression {
    fn evaluate<'a>(
        &self,
        context: &'a Map<String, Value>,
        depth: usize,
    ) -> Result<ExpressionValue<'a>, MarkupError> {
        if depth >= MAX_EXPRESSION_DEPTH {
            return Err(expression_error(
                0,
                "WXML expression exceeds the maximum evaluation depth",
            ));
        }
        let evaluate = |expression: &Self| expression.evaluate(context, depth + 1);
        Ok(match self {
            Self::Literal(value) => value.value(),
            Self::Variable(name) => context
                .get(name)
                .map(ExpressionValue::from_json)
                .unwrap_or(ExpressionValue::Undefined),
            Self::Unary(operator, operand) => {
                let value = evaluate(operand)?;
                match *operator {
                    "!" => ExpressionValue::Bool(!value.truthy()),
                    "+" => ExpressionValue::Number(value.number()),
                    "-" => ExpressionValue::Number(-value.number()),
                    _ => unreachable!("parser restricts unary operators"),
                }
            }
            Self::Binary(operator, left, right) => {
                let left = evaluate(left)?;
                match *operator {
                    "&&" if !left.truthy() => left,
                    "||" if left.truthy() => left,
                    "&&" | "||" => evaluate(right)?,
                    _ => evaluate_expression_binary(operator, left, evaluate(right)?),
                }
            }
            Self::Conditional(condition, consequent, alternate) => {
                if evaluate(condition)?.truthy() {
                    evaluate(consequent)?
                } else {
                    evaluate(alternate)?
                }
            }
            Self::Member(object, key) => evaluate(object)?.member(&evaluate(key)?.string())?,
            Self::Array(entries) => {
                let mut values = Vec::new();
                for entry in entries {
                    match entry {
                        ExpressionArrayEntry::Hole => values.push(ExpressionValue::Undefined),
                        ExpressionArrayEntry::Value(expression) => {
                            values.push(evaluate(expression)?)
                        }
                        ExpressionArrayEntry::Spread(expression) => match evaluate(expression)? {
                            ExpressionValue::Array(entries) => {
                                values.extend(entries.iter().cloned())
                            }
                            ExpressionValue::Json(Value::Array(entries)) => {
                                values.extend(entries.iter().map(ExpressionValue::from_json))
                            }
                            ExpressionValue::String(value) => {
                                values.extend(value.chars().map(|character| {
                                    ExpressionValue::String(character.to_string())
                                }))
                            }
                            _ => {
                                return Err(expression_error(
                                    0,
                                    "WXML array spread requires an array or string",
                                ))
                            }
                        },
                    }
                }
                ExpressionValue::Array(std::rc::Rc::new(values))
            }
            Self::Object(entries) => {
                let mut values = BTreeMap::new();
                for entry in entries {
                    match entry {
                        ExpressionObjectEntry::Value(key, expression) => {
                            values.insert(evaluate(key)?.string(), evaluate(expression)?);
                        }
                        ExpressionObjectEntry::Spread(expression) => match evaluate(expression)? {
                            ExpressionValue::Object(entries) => values.extend(
                                entries
                                    .iter()
                                    .map(|(key, value)| (key.clone(), value.clone())),
                            ),
                            ExpressionValue::Json(Value::Object(entries)) => {
                                values.extend(entries.iter().map(|(key, value)| {
                                    (key.clone(), ExpressionValue::from_json(value))
                                }))
                            }
                            ExpressionValue::Json(Value::Array(entries)) => {
                                values.extend(entries.iter().enumerate().map(|(index, value)| {
                                    (index.to_string(), ExpressionValue::from_json(value))
                                }))
                            }
                            ExpressionValue::Array(entries) => values.extend(
                                entries
                                    .iter()
                                    .enumerate()
                                    .map(|(index, value)| (index.to_string(), value.clone())),
                            ),
                            ExpressionValue::String(value) => {
                                for (index, unit) in value.encode_utf16().enumerate() {
                                    let character = char::from_u32(u32::from(unit)).ok_or_else(|| expression_error(0, "UTF-16 string spread cannot be represented in WXML JSON"))?;
                                    values.insert(
                                        index.to_string(),
                                        ExpressionValue::String(character.to_string()),
                                    );
                                }
                            }
                            _ => {}
                        },
                    }
                }
                ExpressionValue::Object(std::rc::Rc::new(values))
            }
        })
    }
}

fn evaluate_expression_binary<'a>(
    operator: &str,
    left: ExpressionValue<'a>,
    right: ExpressionValue<'a>,
) -> ExpressionValue<'a> {
    match operator {
        "===" => ExpressionValue::Bool(left.strict_equal(&right)),
        "!==" => ExpressionValue::Bool(!left.strict_equal(&right)),
        "==" => ExpressionValue::Bool(left.abstract_equal(&right)),
        "!=" => ExpressionValue::Bool(!left.abstract_equal(&right)),
        "<" | "<=" | ">" | ">=" => {
            let left = left.primitive();
            let right = right.primitive();
            let comparison = match (&left, &right) {
                (ExpressionValue::String(left), ExpressionValue::String(right)) => {
                    Some(left.encode_utf16().cmp(right.encode_utf16()))
                }
                _ => left.number().partial_cmp(&right.number()),
            };
            ExpressionValue::Bool(match comparison {
                Some(std::cmp::Ordering::Less) => operator == "<" || operator == "<=",
                Some(std::cmp::Ordering::Equal) => operator == "<=" || operator == ">=",
                Some(std::cmp::Ordering::Greater) => operator == ">" || operator == ">=",
                None => false,
            })
        }
        "+" => {
            let left = left.primitive();
            let right = right.primitive();
            if matches!(left, ExpressionValue::String(_))
                || matches!(right, ExpressionValue::String(_))
            {
                ExpressionValue::String(format!("{}{}", left.string(), right.string()))
            } else {
                ExpressionValue::Number(left.number() + right.number())
            }
        }
        "-" => ExpressionValue::Number(left.number() - right.number()),
        "*" => ExpressionValue::Number(left.number() * right.number()),
        "/" => ExpressionValue::Number(left.number() / right.number()),
        "%" => ExpressionValue::Number(left.number() % right.number()),
        _ => unreachable!("parser restricts binary operators"),
    }
}

fn has_duplicate_bindings(values: &[String]) -> bool {
    let mut seen = std::collections::HashSet::new();
    values.iter().any(|value| !seen.insert(value))
}

fn bindings_in(value: &str) -> Vec<String> {
    let mut output = std::collections::BTreeSet::new();
    let mut rest = value;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = find_mustache_end(after) else {
            break;
        };
        let expression = after[..end].trim();
        if !expression.is_empty() {
            output.insert(expression.to_owned());
        }
        rest = &after[end + 2..];
    }
    output.into_iter().collect()
}

struct WxmlParser<'a> {
    source: &'a str,
    pos: usize,
}
