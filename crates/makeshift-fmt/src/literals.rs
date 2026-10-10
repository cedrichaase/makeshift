//! Canonical forms of number and string literals (spec §12.7, §12.9).

/// Maximum number of leading or trailing zeros the plain form may need
/// before the exponent form is used.
const MAX_ZEROS: usize = 6;

/// Normalises a number token such as `2.50mm` to `2.5mm` (spec §12.7).
///
/// Works on the decimal digits, never through floating point, so the value
/// is preserved exactly. The unit suffix is kept as written.
pub fn normalize_number(text: &str) -> String {
    let unit_at = text
        .char_indices()
        .find(|&(i, c)| c.is_ascii_alphabetic() && !is_exponent_marker(text, i))
        .map_or(text.len(), |(i, _)| i);
    let (num, unit) = text.split_at(unit_at);

    let (mantissa, exp) = match num.find(['e', 'E']) {
        Some(i) => (&num[..i], num[i + 1..].parse::<i64>().unwrap_or(0)),
        None => (num, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut digits: String = format!("{int}{frac}");
    let mut exp = exp - frac.len() as i64;

    // value = digits × 10^exp; strip leading and trailing zeros.
    let trimmed = digits.trim_start_matches('0');
    digits = trimmed.to_string();
    while digits.ends_with('0') {
        digits.pop();
        exp += 1;
    }
    if digits.is_empty() {
        return format!("0{unit}");
    }

    let k = digits.len() as i64;
    let plain_zeros = if exp >= 0 {
        exp as usize // trailing zeros
    } else if -exp >= k {
        (1 + (-exp - k)) as usize // "0.000ddd": zeros before the first digit
    } else {
        0
    };

    let body = if plain_zeros > MAX_ZEROS {
        let sci_exp = exp + k - 1;
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{sci_exp}")
        } else {
            format!("{first}.{rest}e{sci_exp}")
        }
    } else if exp >= 0 {
        format!("{digits}{}", "0".repeat(exp as usize))
    } else if -exp >= k {
        format!("0.{}{digits}", "0".repeat((-exp - k) as usize))
    } else {
        let split = (k + exp) as usize;
        format!("{}.{}", &digits[..split], &digits[split..])
    };
    format!("{body}{unit}")
}

/// Is the `e` at byte `i` the exponent marker of the number (followed by a
/// digit, or a sign and a digit)?
fn is_exponent_marker(text: &str, i: usize) -> bool {
    let b = text.as_bytes();
    if !matches!(b[i], b'e' | b'E') || i == 0 || !b[i - 1].is_ascii_digit() {
        return false;
    }
    match b.get(i + 1) {
        Some(c) if c.is_ascii_digit() => true,
        Some(b'+' | b'-') => b.get(i + 2).is_some_and(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// Normalises a string token (including its quotes) to minimal escapes
/// (spec §12.9): only `"`, `\` and control characters are escaped; `\u{..}`
/// of a printable character becomes the character. `{{`, `}}` and `{expr}`
/// interpolations are kept as written.
pub fn normalize_string(text: &str) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    out.push('"');
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => push_char(&mut out, '\n'),
                Some('t') => push_char(&mut out, '\t'),
                Some('"') => push_char(&mut out, '"'),
                Some('\\') => push_char(&mut out, '\\'),
                Some('u') => {
                    let mut hex = String::new();
                    if chars.peek() == Some(&'{') {
                        chars.next();
                        for h in chars.by_ref() {
                            if h == '}' {
                                break;
                            }
                            hex.push(h);
                        }
                    }
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => push_char(&mut out, ch),
                        None => {
                            // Invalid escapes never reach the formatter (they are
                            // syntax errors); keep the text just in case.
                            out.push_str("\\u{");
                            out.push_str(&hex);
                            out.push('}');
                        }
                    }
                }
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push_str("{{");
            }
            '{' => {
                out.push('{');
                for h in chars.by_ref() {
                    out.push(h);
                    if h == '}' {
                        break;
                    }
                }
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push_str("}}");
            }
            c => push_char(&mut out, c),
        }
    }
    out.push('"');
    out
}

fn push_char(out: &mut String, c: char) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\t' => out.push_str("\\t"),
        c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
        c => out.push(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let cases = [
            ("2.50mm", "2.5mm"),
            ("1.0", "1"),
            ("007", "7"),
            ("0", "0"),
            ("0.0", "0"),
            ("0.000", "0"),
            ("0e5", "0"),
            ("12", "12"),
            ("0.4", "0.4"),
            ("10", "10"),
            ("100mm", "100mm"),
            ("1e-3", "0.001"),
            ("1e3", "1000"),
            ("1e6", "1000000"),
            ("1e7", "1e7"),
            ("1.5e7", "15000000"),
            ("1.5e8", "1.5e8"),
            ("1e-6", "0.000001"),
            ("1e-7", "1e-7"),
            ("0.00000015", "1.5e-7"),
            ("12.5e-1", "1.25"),
            ("2E+2deg", "200deg"),
            ("0.25in", "0.25in"),
            ("0.250turn", "0.25turn"),
            ("45deg", "45deg"),
            ("1.6mm", "1.6mm"),
            ("6.72", "6.72"),
            ("123456789", "123456789"),
            ("120000000", "1.2e8"),
            ("3e0m", "3m"),
        ];
        for (input, want) in cases {
            assert_eq!(normalize_number(input), want, "{input}");
            assert_eq!(normalize_number(want), want, "idempotent: {want}");
        }
    }

    #[test]
    fn strings() {
        let cases = [
            (r#""plain""#, r#""plain""#),
            (r#""a \"q\" b""#, r#""a \"q\" b""#),
            (r#""\u{41}\u{e9}""#, r#""Aé""#),
            (r#""tab\there""#, r#""tab\there""#),
            (r#""line\nbreak""#, r#""line\nbreak""#),
            (r#""\u{9}""#, r#""\t""#),
            (r#""\u{7}""#, r#""\u{7}""#),
            (r#""{w}x{d} {{lit}}""#, r#""{w}x{d} {{lit}}""#),
            (r#""back\\slash""#, r#""back\\slash""#),
        ];
        for (input, want) in cases {
            assert_eq!(normalize_string(input), want, "{input}");
            assert_eq!(normalize_string(want), want, "idempotent: {want}");
        }
    }
}
