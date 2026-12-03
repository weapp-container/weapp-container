fn matches_wxss_pseudo(pseudo: &str, argument: Option<&str>, node: &WxssSelectorNode) -> bool {
    let pseudo = pseudo.to_ascii_lowercase();
    if pseudo == "not" {
        return argument.is_some_and(|value| !matches_wxss_compound_selector(value, node));
    }
    let Some(index) = node.child_index else {
        // Positional matching requires a render-tree context. Callers that
        // only provide tag/id/classes keep the historical false result for
        // pseudo selectors instead of guessing from incomplete state.
        return false;
    };
    let siblings = node.sibling_count.unwrap_or(index);
    match pseudo.as_str() {
        "first-child" => argument.is_none() && index == 1,
        "last-child" => argument.is_none() && index == siblings,
        "only-child" => argument.is_none() && siblings == 1,
        "nth-child" => argument.is_some_and(|value| matches_nth_child(index, value)),
        _ => false,
    }
}

fn matches_nth_child(index: usize, expression: &str) -> bool {
    let expression = expression.trim().to_ascii_lowercase().replace(' ', "");
    if expression == "odd" {
        return index % 2 == 1;
    }
    if expression == "even" {
        return index.is_multiple_of(2);
    }
    if let Ok(value) = expression.parse::<isize>() {
        return value > 0 && index == value as usize;
    }
    let Some((a, b)) = expression.split_once('n') else {
        return false;
    };
    let coefficient = match a {
        "" | "+" => 1,
        "-" => -1,
        value => value.parse::<isize>().ok().unwrap_or(0),
    };
    let offset = if b.is_empty() {
        0
    } else {
        b.parse::<isize>().ok().unwrap_or(isize::MIN)
    };
    if coefficient == 0 || offset == isize::MIN {
        return false;
    }
    let index = index as isize;
    let delta = index - offset;
    if coefficient > 0 {
        delta >= 0 && delta % coefficient == 0
    } else {
        delta <= 0 && delta % coefficient == 0
    }
}

/// Identity used while resolving WXSS selectors against a rendered WXML path.
/// Keeping this separate from `RenderNode` lets the IR matcher stay independent
/// from any renderer or host representation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WxssSelectorNode {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// One-based element position among the node's siblings. This is present
    /// only when the renderer has a concrete WXML parent context.
    pub child_index: Option<usize>,
    /// Number of element siblings in the same WXML parent.
    pub sibling_count: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WxssSelectorCombinator {
    Descendant,
    Child,
}

fn parse_wxss_selector_chain(selector: &str) -> Option<(Vec<String>, Vec<WxssSelectorCombinator>)> {
    let selector = selector.trim();
    if selector.is_empty() || selector.contains(',') {
        return None;
    }
    let chars: Vec<char> = selector.chars().collect();
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut pending = None;
    let mut index = 0;
    while index < chars.len() {
        let mut had_space = false;
        while index < chars.len() && chars[index].is_whitespace() {
            had_space = true;
            index += 1;
        }
        if index == chars.len() {
            break;
        }
        if chars[index] == '>' {
            if compounds.is_empty() || pending.is_some() {
                return None;
            }
            pending = Some(WxssSelectorCombinator::Child);
            index += 1;
            continue;
        }
        if !compounds.is_empty() {
            let relation = pending
                .take()
                .or_else(|| had_space.then_some(WxssSelectorCombinator::Descendant))?;
            combinators.push(relation);
        }
        let start = index;
        while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '>' {
            index += 1;
        }
        if start == index {
            return None;
        }
        let compound: String = chars[start..index].iter().collect();
        compounds.push(compound);
    }
    (!compounds.is_empty() && pending.is_none() && combinators.len() + 1 == compounds.len())
        .then_some((compounds, combinators))
}

fn matches_wxss_chain_part(
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
    compounds: &[String],
    combinators: &[WxssSelectorCombinator],
    part: usize,
) -> bool {
    if !matches_wxss_compound_selector(&compounds[part], current) {
        return false;
    }
    if part == 0 {
        return true;
    }
    match combinators[part - 1] {
        WxssSelectorCombinator::Child => ancestors.last().is_some_and(|parent| {
            matches_wxss_chain_part(
                parent,
                &ancestors[..ancestors.len() - 1],
                compounds,
                combinators,
                part - 1,
            )
        }),
        WxssSelectorCombinator::Descendant => {
            ancestors.iter().enumerate().rev().any(|(index, ancestor)| {
                matches_wxss_chain_part(
                    ancestor,
                    &ancestors[..index],
                    compounds,
                    combinators,
                    part - 1,
                )
            })
        }
    }
}

/// Match a WXSS selector against a node and its root-to-parent ancestry.
/// Descendant and child combinators are supported while retaining the strict
/// simple-selector grammar used by the existing matcher.
pub fn matches_wxss_selector_with_ancestors(
    selector: &str,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
) -> bool {
    let Some((compounds, combinators)) = parse_wxss_selector_chain(selector) else {
        return false;
    };
    matches_wxss_chain_part(
        current,
        ancestors,
        &compounds,
        &combinators,
        compounds.len() - 1,
    )
}

/// Resolve the declarations applicable to one element, applying WXSS cascade
/// order (important, specificity, then source order).  The returned map is
/// deterministic and contains the winning declaration for each property.
pub fn resolve_wxss_style(
    ir: &WxssIr,
    tag: Option<&str>,
    id: Option<&str>,
    classes: &[&str],
) -> BTreeMap<String, WxssDeclaration> {
    resolve_wxss_style_with_ancestors(ir, tag, id, classes, &[])
}

/// Resolve declarations for a node while applying descendant/child selectors
/// against the supplied root-to-parent ancestry.
pub fn resolve_wxss_style_with_ancestors(
    ir: &WxssIr,
    tag: Option<&str>,
    id: Option<&str>,
    classes: &[&str],
    ancestors: &[WxssSelectorNode],
) -> BTreeMap<String, WxssDeclaration> {
    let current = WxssSelectorNode {
        tag: tag.map(str::to_owned),
        id: id.map(str::to_owned),
        classes: classes.iter().map(|class| (*class).to_owned()).collect(),
        child_index: None,
        sibling_count: None,
    };
    resolve_wxss_style_for_node(ir, &current, ancestors)
}

/// Resolve declarations for a render node carrying positional selector
/// metadata. This powers structural pseudo-classes such as `:first-child`
/// while leaving the tag/id/class-only resolver API source-compatible.
pub fn resolve_wxss_style_for_node(
    ir: &WxssIr,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
) -> BTreeMap<String, WxssDeclaration> {
    resolve_wxss_style_for_node_with_inline(ir, current, ancestors, &[])
}

/// Resolve stylesheet and inline declarations through a single cascade.
/// Author `!important` beats ordinary inline declarations; important inline
/// declarations beat important selector rules. Shorthands are expanded before
/// comparing candidates so source order also applies to their longhands.
pub fn resolve_wxss_style_for_node_with_inline(
    ir: &WxssIr,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
    inline: &[WxssDeclaration],
) -> BTreeMap<String, WxssDeclaration> {
    type CascadeEntry = (bool, bool, (usize, usize, usize), usize, WxssDeclaration);
    let mut winners: BTreeMap<String, CascadeEntry> = BTreeMap::new();
    let mut order = 0usize;
    fn insert(
        winners: &mut BTreeMap<String, CascadeEntry>,
        declaration: &WxssDeclaration,
        inline: bool,
        specificity: (usize, usize, usize),
        order: usize,
    ) {
        for declaration in expand_render_shorthand(declaration) {
            let candidate = (declaration.important, inline, specificity, order);
            let replace = winners
                .get(&declaration.property)
                .is_none_or(|current| candidate > (current.0, current.1, current.2, current.3));
            if replace {
                winners.insert(
                    declaration.property.clone(),
                    (
                        candidate.0,
                        candidate.1,
                        candidate.2,
                        candidate.3,
                        declaration,
                    ),
                );
            }
        }
    }
    fn visit(
        rules: &[WxssRule],
        winners: &mut BTreeMap<String, CascadeEntry>,
        order: &mut usize,
        current: &WxssSelectorNode,
        ancestors: &[WxssSelectorNode],
    ) {
        for rule in rules {
            // Hosts evaluate conditional/import semantics before cascading.
            // Descending here would unconditionally apply false media blocks,
            // keyframe selectors and other non-style-rule children.
            if rule.at_rule.is_some() {
                continue;
            }
            if let Some(specificity) = rule
                .selectors
                .iter()
                .filter(|selector| {
                    matches_wxss_selector_with_ancestors(selector, current, ancestors)
                })
                .map(|selector| selector_specificity(selector))
                .max()
            {
                for declaration in &rule.declarations {
                    insert(winners, declaration, false, specificity, *order);
                    *order += 1;
                }
            }
            visit(&rule.nested, winners, order, current, ancestors);
        }
    }
    visit(&ir.rules, &mut winners, &mut order, current, ancestors);
    for declaration in inline {
        insert(&mut winners, declaration, true, (0, 0, 0), order);
        order += 1;
    }
    winners
        .into_iter()
        .map(|(property, (_, _, _, _, declaration))| (property, declaration))
        .collect()
}

// Expand only shorthands that the portable renderer understands. The original
// property remains available for computed-style inspection; layout consumes
// the independently cascaded longhands rather than imposing map-key order.
fn expand_render_shorthand(declaration: &WxssDeclaration) -> Vec<WxssDeclaration> {
    if let Some(expanded) = crate::layout_values::expand_layout_declaration(declaration) {
        return expanded;
    }
    if declaration.property == "font" {
        return expand_render_font(declaration).unwrap_or_default();
    }
    if let Some(expanded) = expand_render_border(declaration) {
        return expanded;
    }
    let mut result = vec![declaration.clone()];
    let mut add = |property: String, value: String| {
        result.push(WxssDeclaration {
            property,
            value,
            important: declaration.important,
        });
    };
    let expand_quad = |value: &str| -> Option<[String; 4]> {
        let values = value.split_whitespace().collect::<Vec<_>>();
        let [top, right, bottom, left] = match values.as_slice() {
            [a] => [*a, *a, *a, *a],
            [a, b] => [*a, *b, *a, *b],
            [a, b, c] => [*a, *b, *c, *b],
            [a, b, c, d] => [*a, *b, *c, *d],
            _ => return None,
        };
        Some([top.into(), right.into(), bottom.into(), left.into()])
    };
    match declaration.property.as_str() {
        "visibility" if crate::parse_wxss_visibility(&declaration.value).is_err() => {
            return Vec::new();
        }
        "opacity" if crate::parse_wxss_opacity(&declaration.value).is_err() => {
            return Vec::new();
        }
        "z-index" if crate::parse_wxss_z_index(&declaration.value).is_err() => {
            return Vec::new();
        }
        "isolation" if crate::parse_wxss_isolation(&declaration.value).is_err() => {
            return Vec::new();
        }
        "mix-blend-mode" | "contain" | "will-change" | "perspective"
            if crate::parse_wxss_stacking_effect(&declaration.property, &declaration.value)
                .is_err() =>
        {
            return Vec::new();
        }
        "transform" if crate::parse_wxss_transform(&declaration.value).is_err() => {
            return Vec::new();
        }
        "transform-origin" if crate::parse_wxss_transform_origin(&declaration.value).is_err() => {
            return Vec::new();
        }
        "font-size" if parse_wxss_font_size(&declaration.value).is_err() => {
            return Vec::new();
        }
        "line-height" if parse_wxss_line_height(&declaration.value).is_err() => {
            return Vec::new();
        }
        "white-space" if parse_wxss_white_space(&declaration.value).is_err() => {
            return Vec::new();
        }
        "word-break" if parse_wxss_word_break(&declaration.value).is_err() => {
            return Vec::new();
        }
        "text-align" if parse_wxss_text_align(&declaration.value).is_err() => {
            return Vec::new();
        }
        "direction" if parse_wxss_text_direction(&declaration.value).is_err() => {
            return Vec::new();
        }
        "unicode-bidi" if parse_wxss_unicode_bidi(&declaration.value).is_err() => {
            return Vec::new();
        }
        "color" => {
            let value = declaration.value.trim().to_ascii_lowercase();
            if !matches!(
                value.as_str(),
                "currentcolor" | "initial" | "inherit" | "unset"
            ) && parse_wxss_color(&value).is_none()
            {
                // Reject before cascade comparison. Otherwise a malformed
                // late color would erase a valid/inherited foreground and
                // make currentcolor borders silently fall back to black.
                return Vec::new();
            }
        }
        "box-sizing" => {
            let value = declaration.value.trim().to_ascii_lowercase();
            if !matches!(
                value.as_str(),
                "content-box" | "border-box" | "initial" | "inherit" | "unset"
            ) {
                return Vec::new();
            }
            return vec![WxssDeclaration {
                value,
                ..declaration.clone()
            }];
        }
        "overflow" => {
            let values = declaration
                .value
                .split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .collect::<Vec<_>>();
            let (x, y) = match values.as_slice() {
                [value] => (value, value),
                [x, y] => (x, y),
                _ => return Vec::new(),
            };
            if ![x, y].iter().all(|value| {
                matches!(
                    value.as_str(),
                    "visible" | "hidden" | "clip" | "scroll" | "auto"
                )
            }) {
                return Vec::new();
            }
            // Expand before cascade comparison: a later/important shorthand
            // must be able to replace an earlier ordinary axis declaration.
            add("overflow-x".into(), x.clone());
            add("overflow-y".into(), y.clone());
        }
        "overflow-x" | "overflow-y" => {
            if !matches!(
                declaration.value.trim().to_ascii_lowercase().as_str(),
                "visible" | "hidden" | "clip" | "scroll" | "auto"
            ) {
                return Vec::new();
            }
        }
        "margin" | "padding" => {
            if let Some(values) = expand_quad(&declaration.value).filter(|values| {
                values.iter().all(|value| {
                    parse_wxss_length(value)
                        .is_ok_and(|length| declaration.property == "margin" || length.value >= 0.0)
                })
            }) {
                for (edge, value) in ["top", "right", "bottom", "left"].into_iter().zip(values) {
                    add(format!("{}-{edge}", declaration.property), value);
                }
            } else {
                return Vec::new();
            }
        }
        "border-radius" => {
            let mut axes = declaration.value.split('/');
            if let Some(horizontal) = axes.next().and_then(expand_quad) {
                let vertical = match axes.next() {
                    Some(axis) => match expand_quad(axis) {
                        Some(values) => values,
                        None => return Vec::new(),
                    },
                    None => horizontal.clone(),
                };
                if axes.next().is_none()
                    && horizontal.iter().chain(&vertical).all(|value| {
                        parse_wxss_length(value).is_ok_and(|length| length.value >= 0.0)
                    })
                {
                    for (index, corner) in ["top-left", "top-right", "bottom-right", "bottom-left"]
                        .into_iter()
                        .enumerate()
                    {
                        add(
                            format!("border-{corner}-radius"),
                            format!("{} {}", horizontal[index], vertical[index]),
                        );
                    }
                } else {
                    return Vec::new();
                }
            } else {
                return Vec::new();
            }
        }
        "background" if parse_wxss_color(&declaration.value).is_some() => {
            add("background-color".into(), declaration.value.clone())
        }
        _ => {}
    }
    result
}

// Retain the original shorthand so runtimes can explicitly reject the still
// unsupported font-family/style/weight semantics. Valid shorthands nevertheless
// reset and compete with their longhands; invalid ones never enter the cascade.
fn expand_render_font(declaration: &WxssDeclaration) -> Option<Vec<WxssDeclaration>> {
    use crate::text_values::{css_identifier, top_level_arguments};
    const RESET: [(&str, &str); 13] = [
        ("font-style", "normal"),
        ("font-variant", "normal"),
        ("font-weight", "normal"),
        ("font-stretch", "normal"),
        ("font-size", "medium"),
        ("line-height", "normal"),
        ("font-family", "serif"),
        ("font-size-adjust", "none"),
        ("font-kerning", "auto"),
        ("font-optical-sizing", "auto"),
        ("font-feature-settings", "normal"),
        ("font-variation-settings", "normal"),
        ("font-language-override", "normal"),
    ];
    let value = declaration.value.trim();
    let lower = value.to_ascii_lowercase();
    let mut longhands: BTreeMap<&str, String> = RESET
        .into_iter()
        .map(|(key, value)| (key, value.into()))
        .collect();
    if matches!(
        lower.as_str(),
        "initial" | "inherit" | "unset" | "revert" | "revert-layer"
    ) {
        for value in longhands.values_mut() {
            *value = lower.clone();
        }
    } else if matches!(
        lower.as_str(),
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        // A system font requires host font selection. Do not fabricate its
        // size or family; the retained `font` declaration forces an explicit
        // unsupported result until that host-dependent operation exists.
        return Some(vec![declaration.clone()]);
    } else {
        let mut tokens = Vec::new();
        for token in split_wxss_value(value)? {
            let mut start = 0;
            let mut depth = 0usize;
            let mut quote = None;
            let mut escaped = false;
            for (index, character) in token.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if character == '\\' {
                    escaped = true;
                    continue;
                }
                if let Some(expected) = quote {
                    if character == expected {
                        quote = None;
                    }
                    continue;
                }
                match character {
                    '\'' | '"' => quote = Some(character),
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth = depth.checked_sub(1)?,
                    '/' if depth == 0 => {
                        if start < index {
                            tokens.push(&token[start..index]);
                        }
                        tokens.push(&token[index..index + 1]);
                        start = index + 1;
                    }
                    _ => {}
                }
            }
            if start < token.len() {
                tokens.push(&token[start..]);
            }
        }
        let mut unresolved = false;
        for token in &tokens {
            match crate::text_values::font_substitution(token) {
                Some(true) => unresolved = true,
                Some(false) => return None,
                None => {}
            }
        }
        if unresolved {
            return Some(vec![declaration.clone()]);
        }
        let mut index = 0;
        let mut used = BTreeSet::new();
        let mut normals = 0;
        loop {
            let token = *tokens.get(index)?;
            let lower = token.to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                "initial" | "inherit" | "unset" | "revert" | "revert-layer"
            ) && parse_wxss_font_size(token).is_ok()
            {
                longhands.insert("font-size", token.into());
                index += 1;
                break;
            }
            let property = match lower.as_str() {
                "normal" => {
                    normals += 1;
                    if normals > 4 {
                        return None;
                    }
                    index += 1;
                    continue;
                }
                "italic" | "oblique" => "font-style",
                "small-caps" => "font-variant",
                "bold" | "bolder" | "lighter" => "font-weight",
                "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
                | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => {
                    "font-stretch"
                }
                _ if matches!(
                    parse_wxss_line_height(token),
                    Ok(crate::WxssLineHeight::Number(_))
                ) && token.parse::<f64>().ok().is_some_and(|number| {
                    number.is_finite() && (1.0..=1000.0).contains(&number)
                }) =>
                {
                    "font-weight"
                }
                _ => return None,
            };
            if !used.insert(property) || used.len() + normals > 4 {
                return None;
            }
            longhands.insert(property, token.into());
            index += 1;
            if lower == "oblique" {
                if let Some(angle) = tokens.get(index) {
                    let lower = angle.to_ascii_lowercase();
                    if let Some((number, scale)) = [
                        ("deg", 1.0),
                        ("grad", 0.9),
                        ("rad", 180.0 / std::f64::consts::PI),
                        ("turn", 360.0),
                    ]
                    .into_iter()
                    .find_map(|(unit, scale)| {
                        lower.strip_suffix(unit).map(|number| (number, scale))
                    }) {
                        let unsigned = number.strip_prefix('-').unwrap_or(number);
                        if !matches!(
                            parse_wxss_line_height(unsigned),
                            Ok(crate::WxssLineHeight::Number(_))
                        ) {
                            return None;
                        }
                        let number = number.parse::<f64>().ok()? * scale;
                        if !number.is_finite() || !(-90.0..=90.0).contains(&number) {
                            return None;
                        }
                        longhands.insert("font-style", format!("oblique {angle}"));
                        index += 1;
                    }
                }
            }
        }
        if tokens.get(index) == Some(&"/") {
            let line_height = *tokens.get(index + 1)?;
            if parse_wxss_line_height(line_height).is_err()
                || matches!(
                    line_height.to_ascii_lowercase().as_str(),
                    "initial" | "inherit" | "unset" | "revert" | "revert-layer"
                )
            {
                return None;
            }
            longhands.insert("line-height", line_height.into());
            index += 2;
        }
        let family = tokens.get(index..)?.join(" ");
        if family.is_empty() {
            return None;
        }
        for family in top_level_arguments(&family)? {
            let names = split_wxss_value(family)?;
            if names.is_empty() {
                return None;
            }
            if names.len() == 1 && (names[0].starts_with('\'') || names[0].starts_with('"')) {
                let quoted = names[0];
                let expected = quoted.chars().next()?;
                let mut escaped = false;
                let mut closed = false;
                for (index, character) in quoted.char_indices().skip(1) {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if character == '\\' {
                        escaped = true;
                        continue;
                    }
                    if character == expected {
                        if index + character.len_utf8() != quoted.len() {
                            return None;
                        }
                        closed = true;
                        break;
                    }
                    if matches!(character, '\n' | '\r' | '\u{c}') {
                        return None;
                    }
                }
                if !closed {
                    return None;
                }
                continue;
            }
            if names.iter().any(|name| {
                !css_identifier(name)
                    || matches!(
                        name.to_ascii_lowercase().as_str(),
                        "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
                    )
            }) {
                return None;
            }
        }
        longhands.insert("font-family", family);
    }
    let mut result = vec![declaration.clone()];
    result.extend(
        longhands
            .into_iter()
            .map(|(property, value)| WxssDeclaration {
                property: property.into(),
                value,
                important: declaration.important,
            }),
    );
    Some(result)
}

/// Split a declaration value only at top-level CSS whitespace. Function
/// arguments, quoted strings and escaped whitespace stay in one token. This
/// operates after declaration parsing has replaced comments with whitespace.
fn split_wxss_value(value: &str) -> Option<Vec<&str>> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut escaped = false;
    let mut delimiters = Vec::new();
    for (index, character) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            start.get_or_insert(index);
            escaped = true;
            continue;
        }
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }
        if matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{000c}') && delimiters.is_empty() {
            if let Some(start) = start.take() {
                tokens.push(&value[start..index]);
            }
            continue;
        }
        start.get_or_insert(index);
        match character {
            '\'' | '"' => quote = Some(character),
            '(' => delimiters.push(')'),
            '[' => delimiters.push(']'),
            '{' => delimiters.push('}'),
            ')' | ']' | '}' if delimiters.pop() != Some(character) => return None,
            _ => {}
        }
    }
    if escaped || quote.is_some() || !delimiters.is_empty() {
        return None;
    }
    if let Some(start) = start {
        tokens.push(&value[start..]);
    }
    Some(tokens)
}

fn border_width(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "thin" => Some("1px".into()),
        "medium" => Some("3px".into()),
        "thick" => Some("5px".into()),
        _ => {
            let length = parse_wxss_length(value).ok()?;
            let number = ["rpx", "rem", "px", "vw", "vh"]
                .iter()
                .find_map(|unit| lower.strip_suffix(unit))
                .unwrap_or(&lower);
            parse_css_number(number)?;
            if length.value < 0.0
                || matches!(length.unit, WxssLengthUnit::Auto | WxssLengthUnit::Percent)
                || (length.unit == WxssLengthUnit::Number && length.value != 0.0)
                || split_wxss_value(value)?.len() != 1
            {
                return None;
            }
            Some(lower)
        }
    }
}

fn border_style(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "none"
            | "hidden"
            | "solid"
            | "dotted"
            | "dashed"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
    .then_some(lower)
}

fn border_color(value: &str) -> Option<String> {
    if value.eq_ignore_ascii_case("currentcolor") {
        Some("currentcolor".into())
    } else {
        parse_wxss_color(value).map(|_| value.to_owned())
    }
}

/// Border declarations are validated as a unit before entering the cascade.
/// A malformed late shorthand cannot erase a previously valid longhand. All
/// standard border styles are retained; unsupported painting styles must be
/// rejected by a renderer rather than silently becoming solid borders.
fn expand_render_border(declaration: &WxssDeclaration) -> Option<Vec<WxssDeclaration>> {
    const EDGES: [&str; 4] = ["top", "right", "bottom", "left"];
    const COMPONENTS: [&str; 3] = ["width", "style", "color"];
    #[derive(Clone, Copy)]
    enum Kind<'a> {
        All,
        Edge(&'a str),
        Quad(&'a str),
        Longhand(&'a str, &'a str),
    }
    let kind = match declaration.property.as_str() {
        "border" => Kind::All,
        "border-top" => Kind::Edge("top"),
        "border-right" => Kind::Edge("right"),
        "border-bottom" => Kind::Edge("bottom"),
        "border-left" => Kind::Edge("left"),
        "border-width" => Kind::Quad("width"),
        "border-style" => Kind::Quad("style"),
        "border-color" => Kind::Quad("color"),
        property => {
            let tail = property.strip_prefix("border-")?;
            let (edge, component) = tail.split_once('-')?;
            if !EDGES.contains(&edge) || !COMPONENTS.contains(&component) {
                return None;
            }
            Kind::Longhand(edge, component)
        }
    };
    let Some(tokens) = split_wxss_value(&declaration.value) else {
        return Some(Vec::new());
    };
    let global = if let [value] = tokens.as_slice() {
        let lower = value.to_ascii_lowercase();
        matches!(lower.as_str(), "initial" | "inherit" | "unset").then_some(lower)
    } else {
        None
    };
    let normalize = |component: &str, value: &str| match component {
        "width" => border_width(value),
        "style" => border_style(value),
        "color" => border_color(value),
        _ => unreachable!(),
    };
    let emit = |edge: &str, component: &str, value: String| WxssDeclaration {
        property: format!("border-{edge}-{component}"),
        value,
        important: declaration.important,
    };
    if let Kind::Longhand(edge, component) = kind {
        let value = global.or_else(|| match tokens.as_slice() {
            [value] => normalize(component, value),
            _ => None,
        });
        return Some(
            value
                .map(|value| vec![emit(edge, component, value)])
                .unwrap_or_default(),
        );
    }
    let mut result = vec![declaration.clone()];
    if let Kind::Quad(component) = kind {
        let values = if let Some(global) = global {
            [global.clone(), global.clone(), global.clone(), global]
        } else {
            let Some(values) = tokens
                .iter()
                .map(|value| normalize(component, value))
                .collect::<Option<Vec<_>>>()
            else {
                return Some(Vec::new());
            };
            match values.as_slice() {
                [a] => [a.clone(), a.clone(), a.clone(), a.clone()],
                [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
                [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
                [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
                _ => return Some(Vec::new()),
            }
        };
        result.extend(
            EDGES
                .into_iter()
                .zip(values)
                .map(|(edge, value)| emit(edge, component, value)),
        );
        return Some(result);
    }
    let values = if let Some(global) = global {
        [global.clone(), global.clone(), global]
    } else {
        if tokens.is_empty() || tokens.len() > 3 {
            return Some(Vec::new());
        }
        let mut values: [Option<String>; 3] = [None, None, None];
        for token in tokens {
            let Some((index, value)) =
                COMPONENTS
                    .iter()
                    .enumerate()
                    .find_map(|(index, component)| {
                        normalize(component, token).map(|value| (index, value))
                    })
            else {
                return Some(Vec::new());
            };
            if values[index].replace(value).is_some() {
                return Some(Vec::new());
            }
        }
        let [width, style, color] = values;
        [
            width.unwrap_or_else(|| "3px".into()),
            style.unwrap_or_else(|| "none".into()),
            color.unwrap_or_else(|| "currentcolor".into()),
        ]
    };
    for edge in EDGES {
        if matches!(kind, Kind::Edge(selected) if selected != edge) {
            continue;
        }
        result.extend(
            COMPONENTS
                .into_iter()
                .zip(&values)
                .map(|(component, value)| emit(edge, component, value.clone())),
        );
    }
    Some(result)
}
