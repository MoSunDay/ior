//! Zero-dependency pure-functional JSON value, parser, and serializer.

use std::fmt::Write as _;

/// Minimal owned JSON value tree (ordered object entries for deterministic output).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

pub fn json_obj(entries: Vec<(&str, JsonVal)>) -> JsonVal {
    JsonVal::Obj(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

pub fn obj_get<'a>(val: &'a JsonVal, key: &str) -> Option<&'a JsonVal> {
    if let JsonVal::Obj(entries) = val {
        for (k, v) in entries {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

pub fn obj_str<'a>(val: &'a JsonVal, key: &str) -> Option<&'a str> {
    match obj_get(val, key) {
        Some(JsonVal::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

pub fn obj_i64(val: &JsonVal, key: &str) -> Option<i64> {
    match obj_get(val, key) {
        Some(JsonVal::Int(n)) => Some(*n),
        _ => None,
    }
}

pub fn obj_bool(val: &JsonVal, key: &str) -> Option<bool> {
    match obj_get(val, key) {
        Some(JsonVal::Bool(b)) => Some(*b),
        _ => None,
    }
}

pub fn obj_arr<'a>(val: &'a JsonVal, key: &str) -> Option<&'a [JsonVal]> {
    match obj_get(val, key) {
        Some(JsonVal::Arr(a)) => Some(a.as_slice()),
        _ => None,
    }
}

pub fn escape_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub fn to_json(val: &JsonVal) -> String {
    let mut out = String::new();
    write_json(val, &mut out);
    out
}

fn write_json(val: &JsonVal, out: &mut String) {
    match val {
        JsonVal::Null => out.push_str("null"),
        JsonVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonVal::Int(n) => {
            let _ = write!(out, "{n}");
        }
        JsonVal::Str(s) => {
            out.push('"');
            out.push_str(&escape_str(s));
            out.push('"');
        }
        JsonVal::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        JsonVal::Obj(entries) => {
            out.push('{');
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('"');
                out.push_str(&escape_str(k));
                out.push_str("\":");
                write_json(v, out);
            }
            out.push('}');
        }
    }
}

/// Parses a complete UTF-8 JSON value (numbers with fractional parts are
/// rounded/truncated to `i64`, sufficient for desktop pixel coordinates & flags).
pub fn parse_json(src: &str) -> Result<JsonVal, String> {
    let bytes = src.as_bytes();
    let mut pos = 0usize;
    let val = parse_value(bytes, &mut pos)?;
    skip_ws(bytes, &mut pos);
    if pos != bytes.len() {
        return Err(format!("trailing characters at byte {pos}"));
    }
    Ok(val)
}

fn skip_ws(b: &[u8], pos: &mut usize) {
    while *pos < b.len() && b[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
}

fn parse_value(b: &[u8], pos: &mut usize) -> Result<JsonVal, String> {
    skip_ws(b, pos);
    if *pos >= b.len() {
        return Err("unexpected end of JSON".to_string());
    }
    match b[*pos] {
        b'"' => parse_string(b, pos).map(JsonVal::Str),
        b'[' => parse_array(b, pos).map(JsonVal::Arr),
        b'{' => parse_object(b, pos).map(JsonVal::Obj),
        b't' => expect_lit(b, pos, b"true", JsonVal::Bool(true)),
        b'f' => expect_lit(b, pos, b"false", JsonVal::Bool(false)),
        b'n' => expect_lit(b, pos, b"null", JsonVal::Null),
        b'-' | b'0'..=b'9' => parse_number(b, pos).map(JsonVal::Int),
        c => Err(format!("unexpected byte '{}' at {pos}", c as char)),
    }
}

fn expect_lit(b: &[u8], pos: &mut usize, lit: &[u8], val: JsonVal) -> Result<JsonVal, String> {
    if b.len() >= *pos + lit.len() && &b[*pos..*pos + lit.len()] == lit {
        *pos += lit.len();
        Ok(val)
    } else {
        Err(format!("invalid literal at byte {pos}"))
    }
}

fn parse_string(b: &[u8], pos: &mut usize) -> Result<String, String> {
    if *pos >= b.len() || b[*pos] != b'"' {
        return Err(format!("expected '\"' at {pos}"));
    }
    *pos += 1;
    let mut out = String::new();
    while *pos < b.len() {
        let ch = b[*pos];
        if ch == b'"' {
            *pos += 1;
            return Ok(out);
        }
        if ch == b'\\' {
            *pos += 1;
            if *pos >= b.len() {
                return Err("unterminated escape".to_string());
            }
            match b[*pos] {
                b'"' => {
                    out.push('"');
                    *pos += 1;
                }
                b'\\' => {
                    out.push('\\');
                    *pos += 1;
                }
                b'/' => {
                    out.push('/');
                    *pos += 1;
                }
                b'b' => {
                    out.push('\x08');
                    *pos += 1;
                }
                b'f' => {
                    out.push('\x0c');
                    *pos += 1;
                }
                b'n' => {
                    out.push('\n');
                    *pos += 1;
                }
                b'r' => {
                    out.push('\r');
                    *pos += 1;
                }
                b't' => {
                    out.push('\t');
                    *pos += 1;
                }
                b'u' => {
                    *pos += 1;
                    let code = parse_hex4(b, pos)?;
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                other => return Err(format!("invalid escape '\\{}'", other as char)),
            }
        } else {
            let s = std::str::from_utf8(&b[*pos..]).map_err(|_| "invalid utf-8".to_string())?;
            let c = s
                .chars()
                .next()
                .ok_or_else(|| "eof in string".to_string())?;
            out.push(c);
            *pos += c.len_utf8();
        }
    }
    Err("unterminated JSON string".to_string())
}

fn parse_hex4(b: &[u8], pos: &mut usize) -> Result<u32, String> {
    if *pos + 4 > b.len() {
        return Err("truncated \\u escape".to_string());
    }
    let hex = std::str::from_utf8(&b[*pos..*pos + 4]).map_err(|_| "bad \\u".to_string())?;
    *pos += 4;
    u32::from_str_radix(hex, 16).map_err(|_| format!("invalid hex '{hex}'"))
}

fn parse_number(b: &[u8], pos: &mut usize) -> Result<i64, String> {
    let start = *pos;
    if *pos < b.len() && b[*pos] == b'-' {
        *pos += 1;
    }
    let int_start = *pos;
    while *pos < b.len() && b[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos == int_start {
        return Err(format!("invalid number at {start}"));
    }
    let int_end = *pos;
    let mut has_float = false;
    if *pos < b.len() && b[*pos] == b'.' {
        has_float = true;
        *pos += 1;
        while *pos < b.len() && b[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }
    if *pos < b.len() && (b[*pos] == b'e' || b[*pos] == b'E') {
        has_float = true;
        *pos += 1;
        if *pos < b.len() && (b[*pos] == b'+' || b[*pos] == b'-') {
            *pos += 1;
        }
        while *pos < b.len() && b[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }
    let slice = std::str::from_utf8(&b[start..*pos]).map_err(|_| "bad number".to_string())?;
    if has_float {
        let f = slice
            .parse::<f64>()
            .map_err(|e| format!("bad float: {e}"))?;
        Ok(f.round() as i64)
    } else {
        std::str::from_utf8(&b[start..int_end])
            .map_err(|_| "bad int".to_string())?
            .parse::<i64>()
            .map_err(|e| format!("bad int: {e}"))
    }
}

fn parse_array(b: &[u8], pos: &mut usize) -> Result<Vec<JsonVal>, String> {
    *pos += 1; // '['
    let mut items = Vec::new();
    skip_ws(b, pos);
    if *pos < b.len() && b[*pos] == b']' {
        *pos += 1;
        return Ok(items);
    }
    loop {
        items.push(parse_value(b, pos)?);
        skip_ws(b, pos);
        if *pos >= b.len() {
            return Err("unterminated JSON array".to_string());
        }
        match b[*pos] {
            b']' => {
                *pos += 1;
                return Ok(items);
            }
            b',' => *pos += 1,
            c => return Err(format!("expected ',' or ']' at {pos}, got '{}'", c as char)),
        }
    }
}

fn parse_object(b: &[u8], pos: &mut usize) -> Result<Vec<(String, JsonVal)>, String> {
    *pos += 1; // '{'
    let mut entries = Vec::new();
    skip_ws(b, pos);
    if *pos < b.len() && b[*pos] == b'}' {
        *pos += 1;
        return Ok(entries);
    }
    loop {
        skip_ws(b, pos);
        let key = parse_string(b, pos)?;
        skip_ws(b, pos);
        if *pos >= b.len() || b[*pos] != b':' {
            return Err(format!("expected ':' after key '{key}'"));
        }
        *pos += 1;
        let val = parse_value(b, pos)?;
        entries.push((key, val));
        skip_ws(b, pos);
        if *pos >= b.len() {
            return Err("unterminated JSON object".to_string());
        }
        match b[*pos] {
            b'}' => {
                *pos += 1;
                return Ok(entries);
            }
            b',' => *pos += 1,
            c => {
                return Err(format!(
                    "expected ',' or '}}' at {pos}, got '{}'",
                    c as char
                ))
            }
        }
    }
}
