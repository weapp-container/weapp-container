/// Parse named, hexadecimal and RGB/RGBA colors shared by cascade and painting.
/// `currentcolor` needs the element's computed foreground and is deliberately
/// resolved later. Other CSS color spaces and complex backgrounds require
/// separate renderer capabilities.
pub fn parse_wxss_color(value: &str) -> Option<[u8; 4]> {
    let value = value.trim().to_ascii_lowercase();
    if value == "transparent" {
        return Some([0, 0, 0, 0]);
    }
    if let Some(rgb) = named_wxss_color(&value) {
        return Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]);
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.is_ascii() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = hex.as_bytes();
        return match bytes.len() {
            3 | 4 => {
                let component = |index| {
                    (bytes[index] as char)
                        .to_digit(16)
                        .map(|digit| digit as u8 * 17)
                };
                Some([
                    component(0)?,
                    component(1)?,
                    component(2)?,
                    if bytes.len() == 4 { component(3)? } else { 255 },
                ])
            }
            6 | 8 => {
                let component = |start| u8::from_str_radix(&hex[start..start + 2], 16).ok();
                Some([
                    component(0)?,
                    component(2)?,
                    component(4)?,
                    if bytes.len() == 8 { component(6)? } else { 255 },
                ])
            }
            _ => None,
        };
    }
    parse_wxss_rgb_function(&value)
}

fn parse_css_number(value: &str) -> Option<f32> {
    let bytes = value.as_bytes();
    let mut cursor = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let integer_start = cursor;
    while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
        cursor += 1;
    }
    let mut digits = cursor - integer_start;
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        let fraction_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == fraction_start {
            return None;
        }
        digits += cursor - fraction_start;
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(cursor), Some(b'e' | b'E')) {
        cursor += 1;
        if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
            cursor += 1;
        }
        let exponent_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == exponent_start {
            return None;
        }
    }
    if cursor != bytes.len() {
        return None;
    }
    value.parse::<f32>().ok().filter(|value| value.is_finite())
}

fn parse_wxss_rgb_function(value: &str) -> Option<[u8; 4]> {
    let args = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let channel = |value: &str| {
        let (number, percent) = value
            .strip_suffix('%')
            .map(|number| (number, true))
            .unwrap_or((value, false));
        let number = parse_css_number(number)?;
        Some(if percent {
            (number.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8
        } else {
            number.clamp(0.0, 255.0).round() as u8
        })
    };
    let alpha = |value: &str| {
        let (number, scale) = value
            .strip_suffix('%')
            .map(|number| (number, 100.0))
            .unwrap_or((value, 1.0));
        Some((parse_css_number(number)?.clamp(0.0, scale) * 255.0 / scale).round() as u8)
    };
    let (channels, opacity) = if args.contains(',') {
        let values = args.split(',').map(str::trim).collect::<Vec<_>>();
        if !(3..=4).contains(&values.len())
            || !values[..3]
                .iter()
                .all(|value| value.ends_with('%') == values[0].ends_with('%'))
        {
            return None;
        }
        (
            [values[0], values[1], values[2]],
            match values.get(3) {
                Some(value) => Some(alpha(value)?),
                None => None,
            },
        )
    } else {
        let mut parts = args.split('/');
        let values = parts.next()?.split_ascii_whitespace().collect::<Vec<_>>();
        if values.len() != 3 {
            return None;
        }
        let opacity = match parts.next() {
            Some(value) => Some(alpha(value.trim())?),
            None => None,
        };
        if parts.next().is_some() {
            return None;
        }
        ([values[0], values[1], values[2]], opacity)
    };
    Some([
        channel(channels[0])?,
        channel(channels[1])?,
        channel(channels[2])?,
        opacity.unwrap_or(255),
    ])
}

fn named_wxss_color(value: &str) -> Option<u32> {
    Some(match value {
        "aliceblue" => 0xf0f8ff,
        "antiquewhite" => 0xfaebd7,
        "aqua" | "cyan" => 0x00ffff,
        "aquamarine" => 0x7fffd4,
        "azure" => 0xf0ffff,
        "beige" => 0xf5f5dc,
        "bisque" => 0xffe4c4,
        "black" => 0x000000,
        "blanchedalmond" => 0xffebcd,
        "blue" => 0x0000ff,
        "blueviolet" => 0x8a2be2,
        "brown" => 0xa52a2a,
        "burlywood" => 0xdeb887,
        "cadetblue" => 0x5f9ea0,
        "chartreuse" => 0x7fff00,
        "chocolate" => 0xd2691e,
        "coral" => 0xff7f50,
        "cornflowerblue" => 0x6495ed,
        "cornsilk" => 0xfff8dc,
        "crimson" => 0xdc143c,
        "darkblue" => 0x00008b,
        "darkcyan" => 0x008b8b,
        "darkgoldenrod" => 0xb8860b,
        "darkgray" | "darkgrey" => 0xa9a9a9,
        "darkgreen" => 0x006400,
        "darkkhaki" => 0xbdb76b,
        "darkmagenta" => 0x8b008b,
        "darkolivegreen" => 0x556b2f,
        "darkorange" => 0xff8c00,
        "darkorchid" => 0x9932cc,
        "darkred" => 0x8b0000,
        "darksalmon" => 0xe9967a,
        "darkseagreen" => 0x8fbc8f,
        "darkslateblue" => 0x483d8b,
        "darkslategray" | "darkslategrey" => 0x2f4f4f,
        "darkturquoise" => 0x00ced1,
        "darkviolet" => 0x9400d3,
        "deeppink" => 0xff1493,
        "deepskyblue" => 0x00bfff,
        "dimgray" | "dimgrey" => 0x696969,
        "dodgerblue" => 0x1e90ff,
        "firebrick" => 0xb22222,
        "floralwhite" => 0xfffaf0,
        "forestgreen" => 0x228b22,
        "fuchsia" | "magenta" => 0xff00ff,
        "gainsboro" => 0xdcdcdc,
        "ghostwhite" => 0xf8f8ff,
        "gold" => 0xffd700,
        "goldenrod" => 0xdaa520,
        "gray" | "grey" => 0x808080,
        "green" => 0x008000,
        "greenyellow" => 0xadff2f,
        "honeydew" => 0xf0fff0,
        "hotpink" => 0xff69b4,
        "indianred" => 0xcd5c5c,
        "indigo" => 0x4b0082,
        "ivory" => 0xfffff0,
        "khaki" => 0xf0e68c,
        "lavender" => 0xe6e6fa,
        "lavenderblush" => 0xfff0f5,
        "lawngreen" => 0x7cfc00,
        "lemonchiffon" => 0xfffacd,
        "lightblue" => 0xadd8e6,
        "lightcoral" => 0xf08080,
        "lightcyan" => 0xe0ffff,
        "lightgoldenrodyellow" => 0xfafad2,
        "lightgray" | "lightgrey" => 0xd3d3d3,
        "lightgreen" => 0x90ee90,
        "lightpink" => 0xffb6c1,
        "lightsalmon" => 0xffa07a,
        "lightseagreen" => 0x20b2aa,
        "lightskyblue" => 0x87cefa,
        "lightslategray" | "lightslategrey" => 0x778899,
        "lightsteelblue" => 0xb0c4de,
        "lightyellow" => 0xffffe0,
        "lime" => 0x00ff00,
        "limegreen" => 0x32cd32,
        "linen" => 0xfaf0e6,
        "maroon" => 0x800000,
        "mediumaquamarine" => 0x66cdaa,
        "mediumblue" => 0x0000cd,
        "mediumorchid" => 0xba55d3,
        "mediumpurple" => 0x9370db,
        "mediumseagreen" => 0x3cb371,
        "mediumslateblue" => 0x7b68ee,
        "mediumspringgreen" => 0x00fa9a,
        "mediumturquoise" => 0x48d1cc,
        "mediumvioletred" => 0xc71585,
        "midnightblue" => 0x191970,
        "mintcream" => 0xf5fffa,
        "mistyrose" => 0xffe4e1,
        "moccasin" => 0xffe4b5,
        "navajowhite" => 0xffdead,
        "navy" => 0x000080,
        "oldlace" => 0xfdf5e6,
        "olive" => 0x808000,
        "olivedrab" => 0x6b8e23,
        "orange" => 0xffa500,
        "orangered" => 0xff4500,
        "orchid" => 0xda70d6,
        "palegoldenrod" => 0xeee8aa,
        "palegreen" => 0x98fb98,
        "paleturquoise" => 0xafeeee,
        "palevioletred" => 0xdb7093,
        "papayawhip" => 0xffefd5,
        "peachpuff" => 0xffdab9,
        "peru" => 0xcd853f,
        "pink" => 0xffc0cb,
        "plum" => 0xdda0dd,
        "powderblue" => 0xb0e0e6,
        "purple" => 0x800080,
        "rebeccapurple" => 0x663399,
        "red" => 0xff0000,
        "rosybrown" => 0xbc8f8f,
        "royalblue" => 0x4169e1,
        "saddlebrown" => 0x8b4513,
        "salmon" => 0xfa8072,
        "sandybrown" => 0xf4a460,
        "seagreen" => 0x2e8b57,
        "seashell" => 0xfff5ee,
        "sienna" => 0xa0522d,
        "silver" => 0xc0c0c0,
        "skyblue" => 0x87ceeb,
        "slateblue" => 0x6a5acd,
        "slategray" | "slategrey" => 0x708090,
        "snow" => 0xfffafa,
        "springgreen" => 0x00ff7f,
        "steelblue" => 0x4682b4,
        "tan" => 0xd2b48c,
        "teal" => 0x008080,
        "thistle" => 0xd8bfd8,
        "tomato" => 0xff6347,
        "turquoise" => 0x40e0d0,
        "violet" => 0xee82ee,
        "wheat" => 0xf5deb3,
        "white" => 0xffffff,
        "whitesmoke" => 0xf5f5f5,
        "yellow" => 0xffff00,
        "yellowgreen" => 0x9acd32,
        _ => return None,
    })
}

// Count the supported selector compounds, including types after combinators.
// :not() contributes only its argument; punctuation inside [attr] is not a
// second selector (for example, WXML's [bind:tap]).
fn selector_specificity(selector: &str) -> (usize, usize, usize) {
    let mut ids = 0;
    let mut classes = 0;
    let mut tags = 0;
    let bytes = selector.as_bytes();
    let mut start = true;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        match byte {
            b'#' => ids += 1,
            b':' if bytes
                .get(index..index + 4)
                .is_some_and(|name| name.eq_ignore_ascii_case(b"not(")) =>
            {
                index += 4;
                start = true;
                continue;
            }
            b'.' | b':' => classes += 1,
            b'[' => {
                classes += 1;
                while index < bytes.len() && bytes[index] != b']' {
                    index += 1;
                }
            }
            _ if start && (byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) => {
                tags += 1
            }
            _ => {}
        }
        start = byte == b'>' || byte.is_ascii_whitespace();
    }
    (ids, classes, tags)
}
