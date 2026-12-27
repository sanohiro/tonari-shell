// Evaluate decimal-only output helpers without installing locals in the
// caller. On any unsupported operation, discard the frames and run normally.
use crate::Session;
use crate::arithmetic::Variables;
use crate::parser::{Command, Condition, Statement};
use crate::word::{Part, Word};

pub(super) fn capture(session: &Session, name: &str, args: &[Word]) -> Option<i64> {
    let [arg] = args else { return None };
    if !super::can_elide_child(session)
        || session.traps.observes_commands()
        || session.keyword
        || session.shopt.localvar_inherit
        || session.noexec
        || session.posix
        || session.onecmd
        || session.is_nameref("FUNCNEST")
        || session.function_nesting_bound() != 0
        || session.ifs().as_ref() != crate::word::DEFAULT_IFS
    {
        return None;
    }
    let input = match arg {
        Word::Literal(s) => Session::plain_decimal(s)?,
        Word::Expanded(parts) => {
            let [Part::Parameter { name, .. }] = parts.as_slice() else {
                return None;
            };
            if !session.capture_binding(name, true) {
                return None;
            }
            session.scalar_decimal(name)?
        }
        _ => return None,
    };
    // Bound speculative work even when the last command forces a retry.
    call(session, name, input, 0, &mut 1_000_000)
}

fn call(
    session: &Session,
    name: &str,
    input: i64,
    depth: usize,
    budget: &mut usize,
) -> Option<i64> {
    if depth >= 64
        || crate::stack_budget_exceeded()
        || session.traced_functions.contains(name)
        || crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
    {
        return None;
    }
    *budget = budget.checked_sub(1)?;
    let function = super::capture_function(session, name)?;
    let mut body = function.definition.body.statements();
    let mut frame = Frame {
        session,
        locals: [("", None); 6],
    };
    while let Some((statement, tail)) = body.split_first() {
        body = tail;
        match plain(statement)? {
            Command::If(clause) if tail.is_empty() => {
                body = &clause.otherwise;
                for (cond, arm) in &clause.branches {
                    let [test] = cond.as_ref() else { return None };
                    let Command::Arithmetic(expr) = plain(test)? else {
                        return None;
                    };
                    if expr.compiled(&mut frame, false)?.ok()? != 0 {
                        body = arm;
                        break;
                    }
                }
            }
            Command::Scalar(pair) => {
                let value = frame.value(&pair.1, depth, budget)?;
                frame.locals.iter_mut().find(|(key, _)| *key == pair.0)?.1 = Some(value);
            }
            _ => {
                let (program, args) =
                    super::helper::builtin(std::slice::from_ref(statement), session)?;
                match (program, args) {
                    ("local" | "declare" | "typeset", [flag, vars @ ..])
                        if flag.as_literal() == Some("-i") && !vars.is_empty() =>
                    {
                        for var in vars {
                            let (key, value) = match var {
                                Word::Literal(s) => (s.as_str(), None),
                                Word::Declaration(parts) => {
                                    let [Part::Text(prefix), Part::Parameter { name, .. }] =
                                        parts.as_slice()
                                    else {
                                        return None;
                                    };
                                    if name != "1" {
                                        return None;
                                    }
                                    (prefix.strip_suffix('=')?, Some(input))
                                }
                                _ => return None,
                            };
                            if !session.capture_binding(key, true)
                                || frame.locals.iter().any(|(k, _)| *k == key)
                            {
                                return None;
                            }
                            *frame.locals.iter_mut().find(|(k, _)| k.is_empty())? = (key, value);
                        }
                    }
                    ("echo", [word]) if tail.is_empty() => return frame.value(word, depth, budget),
                    ("printf", [format, word])
                        if tail.is_empty()
                            && matches!(format.as_literal(), Some("%s" | "%s\\n" | "%s\n")) =>
                    {
                        return frame.value(word, depth, budget);
                    }
                    _ => return None,
                }
            }
        }
    }
    None
}

fn plain(statement: &Statement) -> Option<&Command> {
    (!statement.negated && statement.condition == Condition::Always).then_some(&statement.command)
}

struct Frame<'a> {
    session: &'a Session,
    // An empty key marks a free slot. Larger frames use the normal evaluator.
    locals: [(&'a str, Option<i64>); 6],
}

impl Frame<'_> {
    fn value(&mut self, word: &Word, depth: usize, budget: &mut usize) -> Option<i64> {
        let parts = match word {
            Word::Literal(text) => return Session::plain_decimal(text),
            Word::Expanded(parts) => parts.as_slice(),
            _ => return None,
        };
        let part = match parts {
            [part] => part,
            [Part::Text(empty), part] if empty.is_empty() => part,
            _ => return None,
        };
        match part {
            Part::Parameter { name, .. } => self.decimal(name),
            Part::Arithmetic { expression, .. } => expression.compiled(self, false)?.ok(),
            Part::Substitution { body, .. }
                if depth < 64 && !crate::stack_budget_exceeded() && body.current(self.session) =>
            {
                let cmd = super::sole_plain_command(&body.parsed)?;
                let [name, arg] = cmd.words() else {
                    return None;
                };
                let n = self.value(arg, depth + 1, budget)?;
                call(self.session, name.as_literal()?, n, depth + 1, budget)
            }
            _ => None,
        }
    }
}

// Only compiled loads are allowed. In particular, never recursively evaluate
// a caller-provided expression as an integer initializer.
impl Variables for Frame<'_> {
    fn session(&self) -> &Session {
        self.session
    }
    fn decimal(&self, name: &str) -> Option<i64> {
        self.locals.iter().find(|(k, _)| *k == name)?.1
    }
    fn get(&self, _: &str) -> Result<Option<String>, &'static str> {
        Err("non-decimal operand")
    }
    fn set(&mut self, _: &str, _: i64) -> Result<(), &'static str> {
        Err("read-only arithmetic")
    }
    fn set_key(&mut self, _: &str, _: String, _: i64) -> Result<(), &'static str> {
        Err("read-only arithmetic")
    }
    fn is_associative(&self, _: &str) -> bool {
        false
    }
}
