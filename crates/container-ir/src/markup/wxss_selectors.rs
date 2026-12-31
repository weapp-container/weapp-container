/// Match a simple WXSS selector against one render node identity. Compound
/// descendant and attribute selectors still require the ancestry-aware API;
/// positional pseudo-classes require render-tree metadata and therefore do
/// not match through this identity-only helper.
pub fn matches_wxss_selector(
    selector: &str,
    tag: Option<&str>,
    id: Option<&str>,
    classes: &[&str],
) -> bool {
    let node = WxssSelectorNode {
        tag: tag.map(str::to_owned),
        id: id.map(str::to_owned),
        classes: classes.iter().map(|class| (*class).to_owned()).collect(),
        child_index: None,
        sibling_count: None,
    };
    matches_wxss_compound_selector(selector, &node, None)
}
fn matches_wxss_attribute(expression: &str, attrs: Option<&BTreeMap<String, String>>) -> bool {
    let (name, expected) = match expression.split_once('=') {
        Some((name, token)) => {
            let expected = match token.chars().next() {
                Some(quote @ ('\'' | '"')) => {
                    let Some(value) = token[1..].strip_suffix(quote) else {
                        return false;
                    };
                    if value.contains([quote, '\\']) {
                        return false;
                    }
                    value
                }
                Some(_)
                    if token
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) =>
                {
                    token
                }
                _ => return false,
            };
            (name, Some(expected))
        }
        None => (expression, None),
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
    {
        return false;
    }
    let Some(value) = attrs.and_then(|a| a.get(name)) else {
        return false;
    };
    // WXML false bindings are absent, but a bare boolean attribute is true.
    if matches!(
        name,
        "disabled" | "checked" | "hidden" | "selected" | "readonly"
    ) && matches!(value.as_str(), "false" | "0")
    {
        return false;
    }
    expected.is_none_or(|text| value == text)
}

/// Match a simple selector against a node carrying positional information.
/// This is kept separate from [`matches_wxss_selector`] so existing callers
/// that only have tag/id/class identity retain the v1 API while renderers can
/// opt into structural pseudo-classes.
fn matches_wxss_compound_selector(
    selector: &str,
    node: &WxssSelectorNode,
    attrs: Option<&BTreeMap<String, String>>,
) -> bool {
    let selector = selector.trim();
    if selector.is_empty()
        || selector.chars().any(|character| {
            character.is_whitespace() || matches!(character, '>' | '+' | '~' | ',')
        })
    {
        return false;
    }
    let bytes = selector.as_bytes();
    let mut index = 0;
    let mut expected_tag = None;
    if bytes
        .first()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        let start = index;
        index += 1;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_'))
        {
            index += 1;
        }
        expected_tag = Some(&selector[start..index]);
    }
    let mut expected_id = None;
    let mut expected_classes = Vec::new();
    let mut pseudo_matches = Vec::new();
    while index < bytes.len() {
        let prefix = bytes[index];
        if prefix == b'[' {
            let Some((expression, _)) = selector[index + 1..].split_once(']') else {
                return false;
            };
            if !matches_wxss_attribute(expression, attrs) {
                return false;
            }
            index += expression.len() + 2;
            continue;
        }
        if prefix != b'#' && prefix != b'.' && prefix != b':' {
            return false;
        }
        index += 1;
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_' | b'@'))
        {
            index += 1;
        }
        if start == index {
            return false;
        }
        if prefix == b':' {
            let pseudo = &selector[start..index];
            let argument = if bytes.get(index) == Some(&b'(') {
                let Some(end) = find_selector_function_end(selector, index) else {
                    return false;
                };
                let argument = selector[index + 1..end].trim();
                index = end + 1;
                Some(argument)
            } else {
                None
            };
            pseudo_matches.push((pseudo, argument));
        } else if prefix == b'#' {
            if expected_id.replace(&selector[start..index]).is_some() {
                return false;
            }
        } else {
            expected_classes.push(&selector[start..index]);
        }
    }
    if !expected_tag.is_none_or(|expected| node.tag.as_deref() == Some(expected))
        || !expected_id.is_none_or(|expected| node.id.as_deref() == Some(expected))
        || !expected_classes
            .into_iter()
            .all(|expected| node.classes.iter().any(|class| class == expected))
    {
        return false;
    }
    pseudo_matches
        .into_iter()
        .all(|(pseudo, argument)| matches_wxss_pseudo(pseudo, argument, node, attrs))
}

fn find_selector_function_end(selector: &str, open: usize) -> Option<usize> {
    let bytes = selector.as_bytes();
    let mut depth = 1usize;
    let mut quote = None;
    let mut index = open + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(current) = quote {
            if byte == b'\\' {
                index = index.saturating_add(2);
                continue;
            }
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'(' {
            depth += 1;
        } else if byte == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

fn matches_wxss_pseudo(
    pseudo: &str,
    argument: Option<&str>,
    node: &WxssSelectorNode,
    attrs: Option<&BTreeMap<String, String>>,
) -> bool {
    let pseudo = pseudo.to_ascii_lowercase();
    if pseudo == "not" {
        return argument.is_some_and(|value| !matches_wxss_compound_selector(value, node, attrs));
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
    attrs: Option<&BTreeMap<String, String>>,
) -> bool {
    if !matches_wxss_compound_selector(&compounds[part], current, attrs) {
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
                None,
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
                    None,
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
    match_subject(selector, current, ancestors, None)
}

fn match_subject(
    selector: &str,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
    attrs: Option<&BTreeMap<String, String>>,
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
        attrs,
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
    resolve_wxss_style_for_element(ir, current, ancestors, inline, None)
}

/// Resolve evaluated element styles with presence and equality selectors on the matched
/// element. Ancestors and the identity-only API retain their original shape.
pub fn resolve_wxss_style_for_element(
    ir: &WxssIr,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
    inline: &[WxssDeclaration],
    attrs: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, WxssDeclaration> {
    let [element, _, _] = resolve_wxss_style_with_generated(ir, current, ancestors, inline, attrs, &[]);
    element
}

/// 同一次选择器匹配分别层叠元素、前置和后置生成内容。行内样式只作用于宿主。
pub fn resolve_wxss_style_with_generated(
    ir: &WxssIr,
    current: &WxssSelectorNode,
    ancestors: &[WxssSelectorNode],
    inline: &[WxssDeclaration],
    attrs: Option<&BTreeMap<String, String>>,
    defaults: &[WxssRule],
) -> [BTreeMap<String, WxssDeclaration>; 3] {
    type CascadeEntry = (bool, bool, (usize, usize, usize), usize, WxssDeclaration);
    let mut winners = Default::default();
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
        winners: &mut [BTreeMap<String, CascadeEntry>; 3],
        order: &mut usize,
        current: &WxssSelectorNode,
        ancestors: &[WxssSelectorNode],
        attrs: Option<&BTreeMap<String, String>>,
    ) {
        for rule in rules {
            // Hosts evaluate conditional/import semantics before cascading.
            // Descending here would unconditionally apply false media blocks,
            // keyframe selectors and other non-style-rule children.
            if rule.at_rule.is_some() {
                continue;
            }
            // All selectors in a list share one source position. The pseudo
            // element contributes the same specificity within its own group.
            let mut best = [None; 3];
            for selector in &rule.selectors {
                let (group, subject) = generated_subject(selector);
                let universal = group != 0 && matches!(subject, "" | "*");
                if universal || match_subject(subject, current, ancestors, attrs) {
                    best[group] = best[group].max(Some(selector_specificity(subject)));
                }
            }
            for (target, specificity) in winners.iter_mut().zip(best) {
                if let Some(specificity) = specificity {
                    for declaration in &rule.declarations {
                        insert(target, declaration, false, specificity, *order);
                        *order += 1;
                    }
                }
            }
            visit(&rule.nested, winners, order, current, ancestors, attrs);
        }
    }
    if !defaults.is_empty() {
        visit(defaults, &mut winners, &mut order, current, ancestors, attrs);
    }
    visit(
        &ir.rules,
        &mut winners,
        &mut order,
        current,
        ancestors,
        attrs,
    );
    for declaration in inline {
        insert(&mut winners[0], declaration, true, (0, 0, 0), order);
        order += 1;
    }
    winners.map(|group| {
        group
            .into_iter()
            .map(|(property, (_, _, _, _, declaration))| (property, declaration))
            .collect()
    })
}

fn generated_subject(selector: &str) -> (usize, &str) {
    let Some((prefix, name)) = selector.trim_end().rsplit_once(':') else {
        return (0, selector);
    };
    let group = if name.eq_ignore_ascii_case("before") {
        1
    } else if name.eq_ignore_ascii_case("after") {
        2
    } else {
        return (0, selector);
    };
    let subject = prefix.strip_suffix(':').unwrap_or(prefix);
    if subject.ends_with(char::is_whitespace) || subject.ends_with('>') {
        return (0, selector);
    }
    (group, subject)
}
