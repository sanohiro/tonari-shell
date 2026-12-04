// A one-command brace function is common in rc files. Build the ordinary AST
// directly when its word boundaries are unambiguous. The full grammar handles
// aliases, lists, redirections, assignments and compound or concatenated words.
use super::{
    Command, Condition, Location, SimpleCommand, Statement, Word, aliases, lexer, reserved,
};
use crate::word::{WordBuilder, is_identifier};
use std::rc::Rc;

fn name(header: &str) -> Option<&str> {
    if !header.ends_with([')', ' ', '\t']) {
        return None;
    }
    let header = header.trim_matches([' ', '\t']);
    let name = match header
        .strip_prefix("function")
        .filter(|rest| rest.starts_with([' ', '\t']))
    {
        Some(rest) => rest.strip_suffix("()").unwrap_or(rest),
        None => header.strip_suffix("()")?,
    }
    .trim_matches([' ', '\t']);
    (is_identifier(name) && !reserved(name)).then_some(name)
}

pub(crate) fn opens_function(line: &str) -> bool {
    let header = line
        .strip_suffix('\n')
        .unwrap_or(line)
        .trim_end_matches([' ', '\t']);
    if let Some(before) = header.strip_suffix('{') {
        return name(before).is_some();
    }
    header.ends_with("()") && name(header).is_some()
}

pub(super) fn parse(source: &str) -> Option<Statement> {
    let line = source
        .strip_suffix('\n')
        .unwrap_or(source)
        .trim_end_matches([' ', '\t']);
    let (header, body) = line.strip_suffix('}')?.split_once('{')?;
    let name = name(header)?;
    if !body.starts_with([' ', '\t', '\n']) || aliases::current().0.is_some() {
        return None;
    }
    // The command must end before the closing brace. A newline or a semicolon
    // terminates it; a space alone is part of the same simple command.
    let tail = body.trim_end_matches([' ', '\t', '\n']);
    let command = if let Some(command) = tail.strip_suffix(';') {
        let command = command.trim_end_matches([' ', '\t']);
        if command.ends_with('\n') {
            return None;
        }
        command
    } else {
        body[tail.len()..].contains('\n').then_some(tail)?
    };
    let text = command.trim_matches([' ', '\t', '\n']);
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let args = if text
        .bytes()
        .all(|b| lexer::plain_byte(b) || matches!(b, b' ' | b'\t'))
    {
        if reserved(text.split([' ', '\t']).next()?) {
            return None;
        }
        None
    } else {
        Some(super::with_source_lines(source, || words(text))?)
    };
    let source_text: Rc<str> = source.into();
    let open = header.len();
    let compact_body = source.len() >= 16 * 1024 && line.len() - open <= source.len() / 4;
    let (body_source, base) = if compact_body {
        let base = header.len() - header.trim_start_matches([' ', '\t']).len();
        let base = if line.len() - base <= source.len() / 4 {
            base
        } else {
            open
        };
        (Rc::from(&source[base..line.len()]), base)
    } else {
        (source_text.clone(), 0)
    };
    let location = |start, end, line| Location {
        source: body_source.clone(),
        subscript_aliases: Default::default(),
        start: start - base,
        end: end - base,
        line,
    };
    let layout = command.len() - command.trim_start_matches([' ', '\t', '\n']).len();
    let start = open + 1 + layout;
    let line_number = super::source_line(source);
    let command_line =
        line_number + memchr::memchr_iter(b'\n', &command.as_bytes()[..layout]).count();
    let command = location(start, start + text.len(), command_line);
    let body = match args {
        Some(args) => FunctionBody::Parsed(simple_command(command, args)),
        None => FunctionBody::Literals {
            command,
            parsed: std::cell::OnceCell::new(),
        },
    };
    let outer = Location {
        source: source_text,
        start: header.len() - header.trim_start_matches([' ', '\t']).len(),
        end: line.len(),
        line: line_number,
        subscript_aliases: Default::default(),
    };
    Some(Statement {
        location: outer,
        condition: Condition::Always,
        negated: false,
        command: Command::Function {
            name: name.to_owned(),
            definition: Rc::new(super::FunctionDefinition {
                declaration_line: line_number,
                body,
                location: location(open, line.len(), line_number),
                rendered_body: Default::default(),
            }),
        },
    })
}

// The spelling and word boundaries of validated literal arguments are independent
// of shell options. Keep their source until the first call needs executable words.
#[derive(Debug)]
pub enum FunctionBody {
    Parsed(Vec<Statement>),
    Literals {
        command: Location,
        parsed: std::cell::OnceCell<Vec<Statement>>,
    },
}

impl FunctionBody {
    pub fn statements(&self) -> &[Statement] {
        match self {
            Self::Parsed(program) => program,
            Self::Literals { command, parsed } => parsed.get_or_init(|| {
                let words = command
                    .text()
                    .split_ascii_whitespace()
                    .map(|s| Word::Literal(s.into()))
                    .collect();
                simple_command(command.clone(), words)
            }),
        }
    }
}

fn simple_command(location: Location, words: Vec<Word>) -> Vec<Statement> {
    vec![Statement {
        location,
        condition: Condition::Always,
        negated: false,
        command: Command::Pipeline(vec![SimpleCommand {
            words,
            ..Default::default()
        }]),
    }]
}

fn words(text: &str) -> Option<Vec<Word>> {
    // A quoted substitution can collect its here-document after the closing
    // brace. The ordinary reader owns both its body and its diagnostics.
    if text.contains("<<") {
        return None;
    }
    let mut rest = text;
    let mut words = Vec::with_capacity(2);
    while !rest.is_empty() {
        let first = rest.as_bytes()[0];
        let word = if matches!(first, b'\'' | b'"') && !words.is_empty() {
            let mut chars = rest[1..].chars();
            let mut word = WordBuilder::default();
            lexer::quoted(&mut chars, first as char, &mut word).ok()?;
            rest = chars.as_str();
            word.finish()
        } else {
            let end = lexer::plain_prefix(rest);
            let (word, tail) = rest.split_at(end);
            if word.is_empty() || words.is_empty() && reserved(word) {
                return None;
            }
            rest = tail;
            Word::Literal(word.to_owned())
        };
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return None;
        }
        words.push(word);
        rest = rest.trim_start_matches([' ', '\t']);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_functions_have_the_full_parsers_words_and_source_locations() {
        for header in ["f()", "  f  ()", "\tfunction f", "function f()"] {
            for body in [
                " :; ",
                "\n\tprintf '%s;' \"$@\"\n",
                "\n\n echo \"雪 $1\"; \n",
                " echo \"$(printf x)\" '' ;",
            ] {
                let source = format!("{header} {{ {body}}}\t\n");
                let mut fast = parse(&source).unwrap();
                let Command::Function { definition, .. } = &mut fast.command else {
                    unreachable!()
                };
                let syntax = Rc::get_mut(definition).unwrap();
                syntax.body = FunctionBody::Parsed(syntax.body.statements().to_vec());
                let (tokens, spans, _) = lexer::lex(&source, false, true).unwrap();
                let normal = super::super::Reader::new(tokens, spans, &source)
                    .list(&[])
                    .unwrap();
                assert_eq!(
                    format!("{fast:?}"),
                    format!("{:?}", normal[0]),
                    "{source:?}"
                );
            }
        }
    }

    #[test]
    fn whitespace_after_a_wrapper_stays_with_the_submitted_line() {
        let source = format!("f() {{ echo ok; }}{}\n", " ".repeat(16384));
        let statement = parse(&source).unwrap();
        assert_eq!(statement.location.full_source().as_ref(), source);
        let Command::Function { definition, .. } = statement.command else {
            panic!()
        };
        assert_eq!(
            definition.location.full_source().as_ref(),
            "f() { echo ok; }"
        );
        assert_eq!(definition.body.statements()[0].location.text(), "echo ok");
    }

    #[test]
    fn ambiguous_or_incomplete_definitions_use_the_full_grammar() {
        for source in [
            "f(){ echo hi }",
            "f(){ echo a; echo b; }",
            "f(){ x=1 cmd; }",
            "f(){ echo 'x'y; }",
            "f(){ echo x >out; }",
            "f(){ echo *; }",
            "f(){ echo x; } >out",
            "f(){ if :; then :; fi; }",
            "f(){ echo 'bad; }",
            "f(){ echo x # a; }",
            "f(){ echo \\}; }",
            "if(){ echo x; }",
            "function f{ echo x; }",
            "f(){ echo x\n ; }",
        ] {
            assert!(parse(source).is_none(), "{source}");
        }
    }
}
