use super::Error;
use super::lexer::{backquote, dollar, quoted};
use crate::word::{Part, Word, WordBuilder};

/// A registered -W list is split on IFS. Shell control operators are data here.
pub(crate) fn parse(text: &str, ifs: &str) -> Result<Vec<Word>, Error> {
    let mut words = Vec::new();
    let mut word = WordBuilder::default();
    let mut started = false;
    let mut braces = 0;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if ifs.contains(c) {
            if started {
                words.push(std::mem::take(&mut word).finish());
                started = false;
                braces = 0;
            }
            continue;
        }
        match c {
            '\'' | '"' => quoted(&mut chars, c, &mut word)?,
            '$' => dollar(&mut chars, &mut word, false)?,
            '`' => backquote(&mut chars, &mut word, false)?,
            '\\' => {
                let next = chars
                    .next()
                    .ok_or(Error::incomplete_message("unfinished completion escape"))?;
                if next == '\n' {
                    continue;
                }
                word.push(next);
            }
            '~' if !started => {
                let suffix = chars.as_str();
                let len = suffix
                    .find(|c| c == '/' || ifs.contains(c))
                    .unwrap_or(suffix.len());
                if crate::word::valid_tilde_user(&suffix[..len]) {
                    word.part(Part::Tilde(format!("~{}", &suffix[..len])));
                    chars = suffix[len..].chars();
                } else {
                    word.push('~');
                }
            }
            '{' => {
                let tail = chars.as_str();
                if let Some(end) = tail.find('}')
                    && let Some(range) = crate::word::brace::Range::parse(&tail[..end])
                {
                    word.part(Part::Range(Box::new(range)));
                    chars = tail[end + 1..].chars();
                } else {
                    word.part(Part::Brace("{"));
                    braces += 1;
                }
            }
            '}' if braces > 0 => {
                word.part(Part::Brace("}"));
                braces -= 1;
            }
            ',' if braces > 0 => word.part(Part::Brace(",")),
            _ => word.push(c),
        }
        started = true;
    }
    if started {
        words.push(word.finish());
    }
    Ok(words)
}
