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
