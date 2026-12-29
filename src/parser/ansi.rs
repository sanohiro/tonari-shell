use super::Error;
use super::Incomplete;
use std::str::Chars;

/// Decode a dollar-single-quoted word. Hex and octal escapes produce bytes,
/// so adjacent escapes may together encode one UTF-8 character.
pub(super) fn quoted(chars: &mut Chars<'_>) -> Result<String, Error> {
    Ok(quoted_fragment(chars)?.into_owned())
}

pub(super) fn quoted_fragment<'a>(
    chars: &mut Chars<'a>,
) -> Result<std::borrow::Cow<'a, str>, Error> {
    let source = chars.as_str();
    let bytes = source.as_bytes();
    let incomplete = || Error::Incomplete(Incomplete::AnsiQuote);
    let first = memchr::memchr2(b'\\', b'\'', bytes).ok_or_else(incomplete)?;
    if bytes[first] == b'\'' {
        *chars = source[first + 1..].chars();
        return Ok(std::borrow::Cow::Borrowed(&source[..first]));
    }
    // Locate the closing quote even when a NUL will stop decoding early.
    // Both delimiters are ASCII, so skipping just the escaped lead byte
    // also works for multibyte scalars.
    let mut at = first;
    loop {
        let start = at + 2;
        let tail = bytes.get(start..).ok_or_else(incomplete)?;
        at = start
            + match tail {
                [b'\\' | b'\'', ..] => 0,
                [_, b'\\' | b'\'', ..] => 1,
                _ => memchr::memchr2(b'\\', b'\'', tail).ok_or_else(incomplete)?,
            };
        if bytes[at] == b'\'' {
            *chars = source[at + 1..].chars();
            return escapes(&source[..at], first, true).map(std::borrow::Cow::Owned);
        }
    }
}

pub(crate) fn decode(source: &str) -> Result<String, Error> {
    match memchr::memchr(b'\\', source.as_bytes()) {
        Some(first) => escapes(source, first, false),
        None => Ok(source.to_owned()),
    }
}

fn escapes(source: &str, first: usize, braced_hex: bool) -> Result<String, Error> {
    let mut bytes = Vec::with_capacity(source.len());
    bytes.extend_from_slice(&source.as_bytes()[..first]);
    let mut chars = source[first..].chars();
    let mut buffer = [0u8; 4];
    while !chars.as_str().is_empty() {
        let rest = chars.as_str();
        chars = match rest.as_bytes() {
            [b'\\', ..] => rest[1..].chars(),
            [c, b'\\', ..] => {
                bytes.push(*c);
                rest[2..].chars()
            }
            literal => {
                let Some(at) = memchr::memchr(b'\\', literal) else {
                    bytes.extend_from_slice(literal);
                    break;
                };
                bytes.extend_from_slice(&literal[..at]);
                rest[at + 1..].chars()
            }
        };
        let Some(escape) = chars.next() else {
            bytes.push(b'\\');
            break;
        };
        let byte = match escape {
            'a' => 7,
            'b' => 8,
            'e' | 'E' => 27,
            'f' => 12,
            'n' => 10,
            'r' => 13,
            't' => 9,
            'v' => 11,
            '\'' | '"' | '\\' | '?' => escape as u8,
            'c' if !chars.as_str().is_empty() => {
                let control = chars.next().unwrap();
                if control == '\\' && chars.as_str().starts_with('\\') {
                    chars.next();
                }
                if !control.is_ascii() {
                    return Err(Error::Invalid("control escape requires an ASCII character"));
                }
                if control == '?' {
                    127
                } else {
                    control as u8 & 31
                }
            }
            '0'..='7' => {
                let first = escape.to_digit(8).unwrap();
                crate::word::quote::char_escape_digits(&mut chars, 8, 2, first).0 as u8
            }
            'x' if braced_hex && chars.as_str().starts_with('{') => {
                chars.next();
                let mut byte = 0u8;
                while let Some(digit) = chars.clone().next().and_then(|c| c.to_digit(16)) {
                    byte = (byte << 4) | digit as u8;
                    chars.next();
                }
                if chars.as_str().starts_with('}') {
                    chars.next();
                }
                byte
            }
            'x' | 'u' | 'U' => {
                let count = match escape {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let digits = chars.as_str();
                let (n, taken) = crate::word::quote::char_escape_digits(&mut chars, 16, count, 0);
                if taken == 0 {
                    bytes.extend_from_slice(&[b'\\', escape as u8]);
                    continue;
                };
                if escape == 'x' || n == 0 {
                    n as u8
                } else {
                    if let Some(character) = char::from_u32(n) {
                        bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                    } else {
                        bytes.extend_from_slice(&[b'\\', escape as u8]);
                        bytes.extend_from_slice(&digits.as_bytes()[..taken]);
                    }
                    continue;
                }
            }
            _ => {
                bytes.push(b'\\');
                bytes.extend_from_slice(escape.encode_utf8(&mut buffer).as_bytes());
                continue;
            }
        };
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid("quoted bytes are not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_bytes_and_unicode_escapes() {
        assert_eq!(
            decode(r"\303\251\xC3\xA9\u00E9\U0001F469").unwrap(),
            "ééé👩"
        );
        assert_eq!(decode(r"\xq\z\cA\c?\c@ignored").unwrap(), "\\xq\\z\x01\x7f");
        assert!(decode(r"\x80").is_err());
    }
}
