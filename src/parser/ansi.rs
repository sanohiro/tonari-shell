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
    let mut start = 0;
    while let Some(relative) = memchr::memchr2(b'\\', b'\'', &bytes[start..]) {
        let at = start + relative;
        if bytes[at] == b'\'' {
            *chars = source[at + 1..].chars();
            return if start == 0 {
                Ok(std::borrow::Cow::Borrowed(&source[..at]))
            } else {
                escapes(&source[..at], true).map(std::borrow::Cow::Owned)
            };
        }
        // Both delimiters are ASCII. For a non-ASCII escaped scalar its
        // continuation bytes cannot match either delimiter in the next scan.
        start = (at + 2).min(bytes.len());
    }
    Err(Error::Incomplete(Incomplete::AnsiQuote))
}

pub(crate) fn decode(source: &str) -> Result<String, Error> {
    escapes(source, false)
}

fn escapes(source: &str, braced_hex: bool) -> Result<String, Error> {
    if memchr::memchr(b'\\', source.as_bytes()).is_none() {
        return Ok(source.to_owned());
    }
    let mut bytes = Vec::with_capacity(source.len());
    let mut chars = source.chars();
    let mut buffer = [0u8; 4];
    loop {
        let rest = chars.as_str();
        let Some(at) = memchr::memchr(b'\\', rest.as_bytes()) else {
            bytes.extend_from_slice(rest.as_bytes());
            break;
        };
        bytes.extend_from_slice(&rest.as_bytes()[..at]);
        chars = rest[at + 1..].chars();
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
