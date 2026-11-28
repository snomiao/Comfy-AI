//! JSON as the TypeScript reads and writes it: `JSON.parse`, `String(value)`
//! (what a template literal does), and `JSON.stringify`.
//!
//! A string that had a lone surrogate (`"\ud800"`) cannot be held in a Rust
//! `String`; it is kept with U+FFFD in its place, which is what bun writes
//! for it on a stream, and marked `lone`, so that code that would have to
//! write it back as JSON can decline.

#[derive(Clone, Debug, PartialEq)]
pub struct JsStr {
    pub text: String,
    pub lone: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(JsStr),
    Arr(Vec<Value>),
    /// In the order the keys first appeared; a key given twice keeps its
    /// first place and its last value, as `JSON.parse` leaves it.
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// `value[key]` for an object; `None` for a key it lacks or a value that
    /// is not an object (callers that look into other values decide first).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(&s.text),
            _ => None,
        }
    }

    /// JavaScript truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.text.is_empty() || s.lone,
            Value::Arr(_) | Value::Obj(_) => true,
        }
    }
}

/// `JSON.parse(text)`, or `None` where it throws.
pub fn parse(text: &str) -> Option<Value> {
    let mut p = Parser { s: text.as_bytes(), i: 0, text };
    p.ws();
    let value = p.value(0)?;
    p.ws();
    (p.i == p.s.len()).then_some(value)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        // JavaScriptCore gives up somewhere deeper than this; nothing that
        // talks this protocol nests so far.
        if depth > 200 {
            return None;
        }
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut entries: Vec<(String, Value)> = Vec::new();
                self.ws();
                if self.eat("}") {
                    return Some(Value::Obj(entries));
                }
                loop {
                    self.ws();
                    if self.s.get(self.i) != Some(&b'"') {
                        return None;
                    }
                    let key = self.string()?.text;
                    self.ws();
                    if !self.eat(":") {
                        return None;
                    }
                    self.ws();
                    let value = self.value(depth + 1)?;
                    match entries.iter_mut().find(|(k, _)| *k == key) {
                        Some(entry) => entry.1 = value,
                        None => entries.push((key, value)),
                    }
                    self.ws();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("}") {
                        return Some(Value::Obj(entries));
                    }
                    return None;
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.eat("]") {
                    return Some(Value::Arr(items));
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("]") {
                        return Some(Value::Arr(items));
                    }
                    return None;
                }
            }
            b'"' => self.string().map(Value::Str),
            b't' => self.eat("true").then_some(Value::Bool(true)),
            b'f' => self.eat("false").then_some(Value::Bool(false)),
            b'n' => self.eat("null").then_some(Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.i;
        let digits = |p: &mut Self| {
            let from = p.i;
            while p.i < p.s.len() && p.s[p.i].is_ascii_digit() {
                p.i += 1;
            }
            p.i - from
        };
        if self.s[self.i] == b'-' {
            self.i += 1;
        }
        match self.s.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return None,
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            if digits(self) == 0 {
                return None;
            }
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return None;
            }
        }
        // Rust rounds a decimal to the nearest double as JavaScript does, and
        // takes one too large for a double as infinity, as JSON.parse does.
        self.text[start..self.i].parse::<f64>().ok().map(Value::Num)
    }

    fn hex4(&mut self) -> Option<u16> {
        let digits = self.text.get(self.i..self.i + 4)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.i += 4;
        u16::from_str_radix(digits, 16).ok()
    }

    fn string(&mut self) -> Option<JsStr> {
        self.i += 1;
        let mut text = String::new();
        let mut lone = false;
        loop {
            let b = *self.s.get(self.i)?;
            match b {
                b'"' => {
                    self.i += 1;
                    return Some(JsStr { text, lone });
                }
                b'\\' => {
                    self.i += 1;
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'"' => text.push('"'),
                        b'\\' => text.push('\\'),
                        b'/' => text.push('/'),
                        b'b' => text.push('\u{8}'),
                        b'f' => text.push('\u{c}'),
                        b'n' => text.push('\n'),
                        b'r' => text.push('\r'),
                        b't' => text.push('\t'),
                        b'u' => {
                            let unit = self.hex4()?;
                            if (0xD800..0xDC00).contains(&unit) && self.s[self.i..].starts_with(b"\\u") {
                                let save = self.i;
                                self.i += 2;
                                match self.hex4() {
                                    Some(low) if (0xDC00..0xE000).contains(&low) => {
                                        let c = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                                        text.push(char::from_u32(c)?);
                                        continue;
                                    }
                                    _ => self.i = save,
                                }
                            }
                            match char::from_u32(u32::from(unit)) {
                                Some(c) => text.push(c),
                                None => {
                                    text.push('\u{FFFD}');
                                    lone = true;
                                }
                            }
                        }
                        _ => return None,
                    }
                }
                0..=0x1f => return None,
                _ => {
                    // One whole character of the (valid UTF-8) text.
                    let rest = &self.text[self.i..];
                    let c = rest.chars().next()?;
                    text.push(c);
                    self.i += c.len_utf8();
                }
            }
        }
    }
}

/// `String(n)` for a number, where the digits are certain: Rust's shortest
/// digits are JavaScript's when there are at most 15 of them (where there are
/// more, two shortest forms can tie and the two languages break the tie
/// differently).
pub fn number_text(n: f64) -> Option<String> {
    if n.is_nan() {
        return Some("NaN".into());
    }
    if n.is_infinite() {
        return Some(if n > 0.0 { "Infinity" } else { "-Infinity" }.into());
    }
    if n == 0.0 {
        return Some("0".into());
    }
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        return Some(format!("{}", n as i64));
    }
    let e = format!("{:e}", n.abs());
    let (mantissa, exponent) = e.split_once('e')?;
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().ok()?;
    if digits.len() > 15 && !(n.fract() == 0.0 && n.abs() < 1e21 && no_tie(n.abs(), &digits, exponent)) {
        return None;
    }
    let k = digits.len() as i32;
    let point = exponent + 1;
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let sign = if point - 1 < 0 { '-' } else { '+' };
        let mantissa = if k == 1 { digits.clone() } else { format!("{}.{}", &digits[..1], &digits[1..]) };
        format!("{mantissa}e{sign}{}", (point - 1).abs())
    };
    Some(if n < 0.0 { format!("-{body}") } else { body })
}

/// For a whole number `x` below 10^21 whose shortest digits (as Rust found
/// them) are `digits` × 10^(exponent + 1 - len): whether no other number of
/// as many digits reads back as `x` and lies as near to it, so that the
/// choice JavaScript makes between the two cannot differ from Rust's.
fn no_tie(x: f64, digits: &str, exponent: i32) -> bool {
    let k = digits.len() as i32;
    let scale = exponent + 1 - k;
    if scale < 0 {
        return false;
    }
    let (Ok(d), Some(unit)) = (digits.parse::<u128>(), 10u128.checked_pow(scale as u32)) else { return false };
    let exact = x as u128;
    let distance = |c: u128| c.abs_diff(exact);
    let mine = distance(d * unit);
    [d.checked_sub(1), d.checked_add(1)].into_iter().flatten().all(|other| {
        let reads_back = format!("{other}e{scale}").parse::<f64>().ok() == Some(x);
        !(reads_back && distance(other * unit) == mine)
    })
}

/// `String(value)`, or `None` where this port is not certain of it.
pub fn js_string(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => number_text(*n)?,
        Value::Str(s) => s.text.clone(),
        Value::Obj(_) => "[object Object]".into(),
        // Array.prototype.join: null and undefined items are empty.
        Value::Arr(items) => {
            let mut parts = Vec::new();
            for item in items {
                parts.push(match item {
                    Value::Null => String::new(),
                    other => js_string(other)?,
                });
            }
            parts.join(",")
        }
    })
}

/// A string as `JSON.stringify` writes it.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `JSON.stringify(value, null, 2)` from `level` on, or `None` where this
/// port is not certain of it.
pub fn pretty(value: &Value, level: usize) -> Option<String> {
    let pad = |n: usize| "  ".repeat(n);
    Some(match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) if !n.is_finite() => "null".into(),
        Value::Num(n) => number_text(*n)?,
        Value::Str(s) if s.lone => return None,
        Value::Str(s) => quote(&s.text),
        Value::Arr(items) if items.is_empty() => "[]".into(),
        Value::Arr(items) => {
            let mut parts = Vec::new();
            for item in items {
                parts.push(format!("{}{}", pad(level + 1), pretty(item, level + 1)?));
            }
            format!("[\n{}\n{}]", parts.join(",\n"), pad(level))
        }
        Value::Obj(entries) if entries.is_empty() => "{}".into(),
        Value::Obj(entries) => {
            let mut parts = Vec::new();
            for (key, item) in own_keys_order(entries) {
                parts.push(format!("{}{}: {}", pad(level + 1), quote(key), pretty(item, level + 1)?));
            }
            format!("{{\n{}\n{}}}", parts.join(",\n"), pad(level))
        }
    })
}

/// The order JavaScript keeps an object's keys in: array indices first, in
/// ascending order, then the others as they were added.
fn own_keys_order(entries: &[(String, Value)]) -> Vec<(&String, &Value)> {
    let index = |key: &str| -> Option<u64> {
        let canonical = key == "0" || (!key.is_empty() && !key.starts_with('0') && key.len() <= 10 && key.bytes().all(|b| b.is_ascii_digit()));
        canonical.then(|| key.parse::<u64>().ok()).flatten().filter(|n| *n < 4_294_967_295)
    };
    let mut indices: Vec<(u64, &String, &Value)> = entries.iter().filter_map(|(k, v)| index(k).map(|n| (n, k, v))).collect();
    indices.sort_by_key(|(n, _, _)| *n);
    let mut out: Vec<(&String, &Value)> = indices.into_iter().map(|(_, k, v)| (k, v)).collect();
    out.extend(entries.iter().filter(|(k, _)| index(k).is_none()).map(|(k, v)| (k, v)));
    out
}

/// `String.prototype.trim`: JavaScript's white space and line terminators.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| {
        matches!(
            c,
            '\t' | '\n'
                | '\u{b}'
                | '\u{c}'
                | '\r'
                | ' '
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_as_json_parse_does() {
        assert_eq!(parse(" {\"a\":1,\"a\":2,\"b\":[true,null]} "), Some(Value::Obj(vec![("a".into(), Value::Num(2.0)), ("b".into(), Value::Arr(vec![Value::Bool(true), Value::Null]))])));
        for bad in ["", "{", "{\"a\":1,}", "[1,]", "01", "1.", ".5", "+1", "'x'", "\"\t\"", "{a:1}", "\u{feff}{}", "nul", "1 2", "\"\\x\""] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        assert_eq!(parse("1e400"), Some(Value::Num(f64::INFINITY)));
        assert_eq!(parse("-0"), Some(Value::Num(-0.0)));
        let s = parse("\"\\ud83d\\ude00\\ud800x\"").unwrap();
        assert_eq!(s, Value::Str(JsStr { text: "\u{1F600}\u{FFFD}x".into(), lone: true }));
    }

    #[test]
    fn numbers_read_as_javascript_writes_them() {
        for (n, text) in [(1.5, "1.5"), (-0.5, "-0.5"), (1e21, "1e+21"), (1e300, "1e+300"), (1.5e-7, "1.5e-7"), (0.000001, "0.000001"), (123456789012.5, "123456789012.5"), (2.0f64.powi(53) - 1.0, "9007199254740991"), (-1e-7, "-1e-7"), (0.1, "0.1"), (100.0, "100")] {
            assert_eq!(number_text(n).as_deref(), Some(text), "{n}");
        }
        assert_eq!(number_text(0.1 + 0.2), None);
        assert_eq!(number_text(9007199254740992.0).as_deref(), Some("9007199254740992"));
        assert_eq!(number_text(2f64.powi(60)).as_deref(), Some("1152921504606847000"));
        assert_eq!(number_text(-123456789012345680000.0).as_deref(), Some("-123456789012345680000"));
    }

    #[test]
    fn strings_and_values() {
        assert_eq!(quote("a\"\\\n\u{1}\u{7f}é"), "\"a\\\"\\\\\\n\\u0001\u{7f}é\"");
        assert_eq!(js_string(&parse("[1,[2,null],\"x\",{}]").unwrap()).as_deref(), Some("1,2,,x,[object Object]"));
        assert_eq!(pretty(&parse("{\"a\":[],\"b\":{},\"c\":[1,{\"d\":null}]}").unwrap(), 0).as_deref(), Some("{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": null\n    }\n  ]\n}"));
        assert_eq!(pretty(&parse("{\"b\":1,\"10\":2,\"2\":3,\"01\":4,\"a\":5}").unwrap(), 0).as_deref(), Some("{\n  \"2\": 3,\n  \"10\": 2,\n  \"b\": 1,\n  \"01\": 4,\n  \"a\": 5\n}"));
        assert_eq!(js_trim("\u{feff} a b\u{3000}\r\n"), "a b");
        assert_eq!(js_trim("\u{85}x"), "\u{85}x");
    }
}
