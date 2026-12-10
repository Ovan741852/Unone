//! A Luau lexer just deep enough for asset evidence: strings decoded, comments
//! dropped, interpolation kept opaque, everything else a name or one character.

pub(super) fn tokens(text: &str) -> Result<Vec<Token>, &'static str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if bytes.get(at..at + 2) == Some(b"--") {
            at = comment_end(bytes, at)?;
            continue;
        }
        let (token, next) = if let Some((equals, start)) = long_open(bytes, at) {
            long_string(text, at, equals, start)?
        } else if matches!(bytes[at], b'\'' | b'"') {
            quoted(text, at)?
        } else if bytes[at] == b'`' {
            interpolated(bytes, at)?
        } else {
            word(text, at)
        };
        out.push(token);
        at = next;
    }
    Ok(out)
}

/// Where the comment at `at` (`--`) ends: past a block comment's closing
/// bracket, or at the end of its line.
fn comment_end(bytes: &[u8], mut at: usize) -> Result<usize, &'static str> {
    if let Some((equals, start)) = long_open(bytes, at + 2) {
        return Ok(long_end(bytes, start, equals).ok_or("Unclosed block comment")? + equals + 2);
    }
    while at < bytes.len() && bytes[at] != b'\n' {
        at += 1;
    }
    Ok(at)
}

/// A `[==[ ... ]==]` string, without the newline that may follow its opening.
fn long_string(text: &str, offset: usize, equals: usize, start: usize) -> Result<(Token, usize), &'static str> {
    let end = long_end(text.as_bytes(), start, equals).ok_or("Unclosed long string")?;
    let body = &text[start..end];
    let value = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix(['\r', '\n']))
        .unwrap_or(body);
    let token = Token {
        value: value.into(),
        string: true,
        offset,
    };
    Ok((token, end + equals + 2))
}

/// A quoted string, with its escapes decoded.
fn quoted(text: &str, offset: usize) -> Result<(Token, usize), &'static str> {
    let bytes = text.as_bytes();
    let start = offset + 1;
    let end = closing(bytes, start, bytes[offset]).ok_or("Unclosed quoted string")?;
    let token = Token {
        value: decode_string(&text[start..end])?,
        string: true,
        offset,
    };
    Ok((token, end + 1))
}

/// Interpolated Luau strings are intentionally not evaluated or attributed to an asset.
fn interpolated(bytes: &[u8], offset: usize) -> Result<(Token, usize), &'static str> {
    let end = closing(bytes, offset + 1, b'`').ok_or("Unclosed interpolated string")?;
    let token = Token {
        value: "<interpolation>".into(),
        string: false,
        offset,
    };
    Ok((token, end + 1))
}

/// Where the `close` byte ends a string whose body starts at `from`, skipping
/// backslash escapes.
fn closing(bytes: &[u8], from: usize, close: u8) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() && bytes[at] != close {
        if bytes[at] == b'\\' {
            at += 1;
        }
        at += 1;
    }
    (at < bytes.len()).then_some(at)
}

/// A name, or else one character.
fn word(text: &str, offset: usize) -> (Token, usize) {
    let bytes = text.as_bytes();
    let mut at = offset + 1;
    if bytes[offset].is_ascii_alphabetic() || bytes[offset] == b'_' {
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
    } else {
        while at < bytes.len() && !text.is_char_boundary(at) {
            at += 1;
        }
    }
    let token = Token {
        value: text[offset..at].into(),
        string: false,
        offset,
    };
    (token, at)
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

pub(super) fn decode_string(value: &str) -> Result<String, &'static str> {
    let mut chars = value.chars().peekable();
    let mut out = Vec::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            utf8(&mut out, ch);
            continue;
        }
        let next = chars.next().ok_or("Invalid string escape")?;
        match next {
            'n' => out.push(b'\n'),
            'r' => out.push(b'\r'),
            't' => out.push(b'\t'),
            'a' => out.push(7),
            'b' => out.push(8),
            'f' => out.push(12),
            'v' => out.push(11),
            '\\' | '\'' | '"' => utf8(&mut out, next),
            '\n' => out.push(b'\n'),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(b'\n');
            }
            'z' => {
                while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
                    chars.next();
                }
            }
            'x' => out.push(hex_escape(&mut chars)?),
            'u' => utf8(&mut out, unicode_escape(&mut chars)?),
            '0'..='9' => out.push(decimal_escape(next, &mut chars)?),
            _ => return Err("Unsupported string escape"),
        }
    }
    String::from_utf8(out).map_err(|_| "String escape produces non-UTF8 bytes")
}

fn utf8(out: &mut Vec<u8>, ch: char) {
    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
}

/// `\xXX`: exactly two hex digits.
fn hex_escape(chars: &mut Chars<'_>) -> Result<u8, &'static str> {
    let hex: String = chars.by_ref().take(2).collect();
    if hex.len() != 2 {
        return Err("Invalid hex escape");
    }
    u8::from_str_radix(&hex, 16).map_err(|_| "Invalid hex escape")
}

/// `\u{XXX}`: a hex code point in braces.
fn unicode_escape(chars: &mut Chars<'_>) -> Result<char, &'static str> {
    if chars.next() != Some('{') {
        return Err("Invalid Unicode escape");
    }
    let mut hex = String::new();
    loop {
        match chars.next() {
            Some('}') => break,
            Some(ch) => hex.push(ch),
            None => return Err("Invalid Unicode escape"),
        }
    }
    char::from_u32(u32::from_str_radix(&hex, 16).map_err(|_| "Invalid Unicode escape")?)
        .ok_or("Invalid Unicode escape")
}

/// `\ddd`: up to three decimal digits, `first` among them.
fn decimal_escape(first: char, chars: &mut Chars<'_>) -> Result<u8, &'static str> {
    let mut number = first.to_string();
    for _ in 0..2 {
        if chars.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            number.push(chars.next().unwrap());
        }
    }
    number.parse::<u8>().map_err(|_| "Invalid decimal escape")
}

#[derive(Debug)]
pub(super) struct Token {
    pub(super) value: String,
    pub(super) string: bool,
    pub(super) offset: usize,
}

fn long_open(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let mut end = at + 1;
    while bytes.get(end) == Some(&b'=') {
        end += 1;
    }
    (bytes.get(end) == Some(&b'[')).then_some((end - at - 1, end + 1))
}

fn long_end(bytes: &[u8], start: usize, equals: usize) -> Option<usize> {
    (start..bytes.len()).find(|&at| {
        bytes[at] == b']'
            && bytes
                .get(at + 1..at + 1 + equals)
                .is_some_and(|slice| slice.iter().all(|byte| *byte == b'='))
            && bytes.get(at + equals + 1) == Some(&b']')
    })
}
