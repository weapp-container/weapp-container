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
