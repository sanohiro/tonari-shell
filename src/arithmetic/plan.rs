// Only ordinary decimal loads and eager binary operators are compiled. A
// dynamic value, array or lazy branch goes through the full arithmetic parser.
// No assignment occurs until every operand has been resolved successfully.
use super::{Binary, Evaluation, Parser, Token, Variables, number, precedence};

#[derive(Debug, Clone)]
enum Op {
    Number(i64),
    Load(Box<str>),
    Binary(Binary),
}

#[derive(Debug, Clone)]
pub(crate) struct Program {
    ops: Box<[Op]>,
    target: Option<(Box<str>, Option<Binary>)>,
}

impl Program {
    pub(super) fn compile(source: &str) -> Option<Self> {
        // A leading $name can use a decimal load when substituting the
        // value cannot change the parse or the diagnostic (checked below).
        let parameter = source
            .trim_start_matches([' ', '\t', '\n'])
            .strip_prefix('$');
        let source = parameter.unwrap_or(source);
        if source.len() > 256 || source.contains(['$', '[', '\\', '"', '`']) {
            return None;
        }
        let mut parser = Parser::new(source);
        let mut ops = Vec::new();
        let mut operators = Vec::new();
        let mut target = None;
        let mut operand = true;
        let mut stack = 0usize;
        loop {
            parser.advance().ok()?;
            match parser.token {
                Token::End => break,
                Token::Op("(") if operand => {
                    operators.push("(");
                    continue;
                }
                Token::Number(s) if operand => ops.push(Op::Number(number(s).ok()?)),
                Token::Name(s) if operand && crate::word::is_identifier(s) => {
                    ops.push(Op::Load(s.into()))
                }
                Token::Op(")") if !operand => {
                    loop {
                        let op = operators.pop()?;
                        if op == "(" {
                            break;
                        }
                        ops.push(Op::Binary(Binary::parse(op)?));
                        stack = stack.checked_sub(1)?;
                    }
                    continue;
                }
                Token::Op(op) if !operand => {
                    let (prec, right) = precedence(op)?;
                    if matches!(op, "," | "?" | "||" | "&&") {
                        return None;
                    }
                    if prec == 2 {
                        if target.is_some() || ops.len() != 1 || !operators.is_empty() {
                            return None;
                        }
                        let Op::Load(name) = ops.pop()? else {
                            return None;
                        };
                        if !source
                            .trim_start()
                            .strip_prefix(name.as_ref())?
                            .trim_start()
                            .starts_with(op)
                        {
                            return None;
                        }
                        target = Some((
                            name,
                            if op == "=" {
                                None
                            } else {
                                Some(Binary::parse(op.strip_suffix('=')?)?)
                            },
                        ));
                        stack = 0;
                    } else {
                        while let Some(&top) = operators.last() {
                            if top == "(" {
                                break;
                            }
                            let (prev, _) = precedence(top)?;
                            if prev < prec || right && prev == prec {
                                break;
                            }
                            ops.push(Op::Binary(Binary::parse(operators.pop()?)?));
                            stack = stack.checked_sub(1)?;
                        }
                        operators.push(op);
                    }
                    operand = true;
                    continue;
                }
                _ => return None,
            }
            stack += 1;
            if stack > 16 {
                return None;
            }
            operand = false;
        }
        if operand {
            return None;
        }
        for op in operators.into_iter().rev() {
            if op == "(" {
                return None;
            }
            ops.push(Op::Binary(Binary::parse(op)?));
            stack = stack.checked_sub(1)?;
        }
        if parameter.is_some()
            && !matches!(ops.as_slice(),
                [Op::Load(name), Op::Number(_), Op::Binary(Binary::Add | Binary::Subtract | Binary::Multiply)]
                    if target.is_none() && source.starts_with(name.as_ref()))
        {
            return None;
        }
        (stack == 1).then(|| Self {
            ops: ops.into_boxed_slice(),
            target,
        })
    }

    pub(super) fn preserves_ifs(&self, session: &crate::Session) -> bool {
        self.target
            .as_ref()
            .is_none_or(|(name, _)| name.as_ref() != "IFS" && !session.is_nameref(name))
    }

    pub(super) fn run(
        &self,
        vars: &mut dyn Variables,
        permit_store: bool,
    ) -> Option<Evaluation<i64>> {
        if !permit_store && self.target.is_some() {
            return None;
        }
        if self.target.is_none()
            && let [Op::Load(name), Op::Number(n), Op::Binary(op)] = self.ops.as_ref()
        {
            return Some(op.apply(vars.decimal(name)?, *n).map_err(Into::into));
        }
        let lhs = if let Some((name, op)) = &self.target
            && op.is_some()
        {
            vars.decimal(name)?
        } else {
            0
        };
        let mut stack = [0; 16];
        let mut top = 0usize;
        for op in &self.ops {
            let value = match op {
                Op::Number(n) => *n,
                Op::Load(name) => vars.decimal(name)?,
                Op::Binary(op) => {
                    top -= 2;
                    match op.apply(stack[top], stack[top + 1]) {
                        Ok(n) => n,
                        Err(e) => return Some(Err(e.into())),
                    }
                }
            };
            stack[top] = value;
            top += 1;
        }
        let mut value = stack[0];
        if let Some((name, op)) = &self.target {
            if let Some(op) = op {
                value = match op.apply(lhs, value) {
                    Ok(n) => n,
                    Err(e) => return Some(Err(e.into())),
                };
            }
            return Some(vars.write_scalar(name, value).map(|()| value));
        }
        Some(Ok(value))
    }
}
