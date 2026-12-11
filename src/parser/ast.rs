use super::*;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Target {
    ReadWrite,
    Clobber,
    NoClobber,
    CloseMoved,
    Read,
    Write,
    Append,
    Duplicate,
    OutputWord,
    MoveWord,
    HereDoc { expand: bool },
    HereString,
}

#[derive(Debug, Clone)]
pub struct Redirect<W = String> {
    pub line: usize,
    pub variable: Option<Box<str>>,
    pub spelling: Option<Rc<str>>,
    pub fd: i32,
    pub target: Target,
    pub word: W,
}

// Ordinary keyword operands keep their name in the word itself. Only indexed
// syntax and operands beyond the inline bitset need an additional spelling.
#[derive(Default, Debug, Clone)]
pub struct KeywordArgs {
    plain: u64,
    other: Option<Rc<Vec<(usize, String)>>>,
}

impl KeywordArgs {
    pub(super) fn record(&mut self, index: usize, name: &str) {
        if index < u64::BITS as usize && !name.contains('[') {
            self.plain |= 1 << index;
        } else {
            Rc::make_mut(self.other.get_or_insert_with(Default::default))
                .push((index, name.into()));
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.plain == 0 && self.other.is_none()
    }

    pub(crate) fn key<'a>(&'a self, index: usize, word: &'a Word) -> Option<&'a str> {
        if index < u64::BITS as usize && self.plain & (1 << index) != 0 {
            let text = match word {
                Word::Literal(text) => text.as_str(),
                Word::Expanded(parts) | Word::Declaration(parts) => {
                    let crate::word::Part::Text(text) = parts.first()? else {
                        return None;
                    };
                    text.as_str()
                }
            };
            return Some(text.split_once('=').map_or(text, |(name, _)| name));
        }
        let other = self.other.as_ref()?;
        let pos = other.binary_search_by_key(&index, |(i, _)| *i).ok()?;
        Some(&other[pos].1)
    }
}

#[derive(Debug, Clone)]
pub struct SimpleCommand<W = String> {
    pub location: Option<Box<Location>>,
    // A lone external can directly replace its explicit subshell or coprocess
    // even when the command has redirections of its own.
    pub direct_exec: bool,
    // The implicit 2>&1 in |& lies outside this stage's source location.
    pub(crate) pipe_stderr: bool,
    pub compound: Option<std::rc::Rc<Command>>,
    pub words: Vec<W>,
    pub redirects: Vec<Redirect<W>>,
    pub assignments: Vec<(String, Assignment<W>)>,
    pub keyword_args: KeywordArgs,
}

impl<W> Default for SimpleCommand<W> {
    fn default() -> Self {
        Self {
            location: None,
            direct_exec: false,
            pipe_stderr: false,
            compound: None,
            words: Vec::new(),
            redirects: Vec::new(),
            assignments: Vec::new(),
            keyword_args: KeywordArgs::default(),
        }
    }
}

impl<W> SimpleCommand<W> {
    pub(super) fn empty(&self) -> bool {
        self.compound.is_none()
            && self.words.is_empty()
            && self.redirects.is_empty()
            && self.assignments.is_empty()
    }
}

pub type Pipeline<W = String> = Box<[SimpleCommand<W>]>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Condition {
    Always,
    Success,
    Failure,
}

impl Condition {
    pub fn allows(self, status: u8) -> bool {
        match self {
            Self::Always => true,
            Self::Success => status == 0,
            Self::Failure => status != 0,
        }
    }
}

#[derive(Debug)]
pub(super) struct SourceUnit {
    pub(super) text: Rc<str>,
    pub(super) subscript_aliases: crate::alias::Aliases,
}

#[derive(Debug, Clone)]
enum Coordinates {
    Inline { start: u32, end: u32, line: u32 },
    Wide(Rc<(std::ops::Range<usize>, usize)>),
}

impl Coordinates {
    fn new(range: std::ops::Range<usize>, line: usize) -> Self {
        if let (Ok(start), Ok(end), Ok(line)) = (
            u32::try_from(range.start),
            u32::try_from(range.end),
            u32::try_from(line),
        ) {
            Self::Inline { start, end, line }
        } else {
            Self::Wide(Rc::new((range, line)))
        }
    }
}

#[derive(Debug, Clone)]
pub struct Location {
    pub(super) unit: Rc<SourceUnit>,
    coordinates: Coordinates,
}
impl Location {
    pub(super) fn new(unit: Rc<SourceUnit>, start: usize, end: usize, line: usize) -> Self {
        Self {
            unit,
            coordinates: Coordinates::new(start..end, line),
        }
    }
    pub(crate) fn range(&self) -> std::ops::Range<usize> {
        match &self.coordinates {
            Coordinates::Inline { start, end, .. } => *start as usize..*end as usize,
            Coordinates::Wide(loc) => loc.0.clone(),
        }
    }
    pub(crate) fn line(&self) -> usize {
        match &self.coordinates {
            Coordinates::Inline { line, .. } => *line as usize,
            Coordinates::Wide(loc) => loc.1,
        }
    }
    pub(crate) fn set_line(&mut self, line: usize) {
        self.coordinates = Coordinates::new(self.range(), line);
    }
    pub(super) fn set_range(&mut self, range: std::ops::Range<usize>) {
        self.coordinates = Coordinates::new(range, self.line());
    }
    pub(super) fn from_source(
        source: Rc<str>,
        subscript_aliases: crate::alias::Aliases,
        start: usize,
        end: usize,
        line: usize,
    ) -> Self {
        Self::new(
            Rc::new(SourceUnit {
                text: source,
                subscript_aliases,
            }),
            start,
            end,
            line,
        )
    }
    pub(crate) fn label(source: String, line: usize) -> Self {
        let len = source.len();
        Self::from_source(source.into(), Default::default(), 0, len, line)
    }
    pub(crate) fn full_source(&self) -> &Rc<str> {
        &self.unit.text
    }
    pub(super) fn subscript_aliases(&self) -> &crate::alias::Aliases {
        &self.unit.subscript_aliases
    }
    pub(super) fn set_subscript_aliases(&mut self, aliases: crate::alias::Aliases) {
        if self.unit.subscript_aliases.0.is_none() && aliases.0.is_none() {
            return;
        }
        self.unit = Rc::new(SourceUnit {
            text: self.unit.text.clone(),
            subscript_aliases: aliases,
        });
    }
    pub fn text(&self) -> &str {
        &self.unit.text[self.range()]
    }

    pub(crate) fn compact_idle_source(&mut self) {
        let len = self.range().len();
        if self.unit.text.len() > 64 * 1024 && len < self.unit.text.len() / 4 {
            let text: Rc<str> = self.text().into();
            self.unit = Rc::new(SourceUnit {
                text,
                subscript_aliases: self.unit.subscript_aliases.clone(),
            });
            self.set_range(0..len);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub location: Location,
    pub condition: Condition,
    pub negated: bool,
    pub command: Command,
}

impl Statement {
    pub(crate) fn single_stage(&self) -> Option<&SimpleCommand<Word>> {
        let Command::Pipeline(stages) = &self.command else {
            return None;
        };
        match stages.as_ref() {
            [cmd] => Some(cmd),
            _ => None,
        }
    }

    pub(crate) fn plain_words(&self) -> Option<&[Word]> {
        match &self.command {
            Command::Simple(words) => Some(words),
            Command::Pipeline(stages) => match stages.as_ref() {
                [cmd]
                    if cmd.compound.is_none()
                        && cmd.assignments.is_empty()
                        && cmd.redirects.is_empty() =>
                {
                    Some(&cmd.words)
                }
                _ => None,
            },
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum CasePattern {
    Fixed(Matcher<String>),
    Extended(String, crate::pattern::extended::StaticMatcher),
    Dynamic(Word, crate::pattern::extended::StaticMatcher),
}

impl CasePattern {
    pub(super) fn new(word: Word) -> Self {
        use crate::word::Part;
        match word {
            Word::Literal(text) => Self::Fixed(Matcher::Literal(text)),
            Word::Expanded(ref parts)
                if parts
                    .iter()
                    .all(|p| matches!(p, Part::Text(_) | Part::Pattern(_))) =>
            {
                if READ_OPTIONS.get().extglob && parts.iter().any(|part| matches!(part, Part::Pattern(s) if crate::pattern::extended::has_group(s))) {
                    let text = word.extended_pattern(&|_| None, &[]);
                    return Self::Extended(text, Default::default());
                }
                Self::Fixed(Matcher::new(word.pattern(&|_| None, &[])))
            }
            word => Self::Dynamic(word, Default::default()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseEnd {
    Stop,
    FallThrough,
    Retest,
}

#[derive(Debug)]
pub struct ShortCaseLiteral {
    len: u8,
    bytes: [u8; 21],
}

#[derive(Debug)]
pub enum CaseArmHead {
    Star(CaseEnd),
    ShortLiteral(ShortCaseLiteral, CaseEnd),
    LongLiteral(Box<str>, CaseEnd),
    One(Box<CasePattern>, CaseEnd),
    Many(Box<[CasePattern]>, CaseEnd),
}

impl CaseArmHead {
    pub(crate) fn from_single(pattern: CasePattern, end: CaseEnd) -> Self {
        match pattern {
            CasePattern::Fixed(Matcher::Star(ref s, 0)) if s == "*" => Self::Star(end),
            CasePattern::Fixed(Matcher::Literal(text)) => {
                if text.len() <= 21 {
                    let mut bytes = [0u8; 21];
                    bytes[..text.len()].copy_from_slice(text.as_bytes());
                    Self::ShortLiteral(
                        ShortCaseLiteral {
                            len: text.len() as u8,
                            bytes,
                        },
                        end,
                    )
                } else {
                    Self::LongLiteral(text.into_boxed_str(), end)
                }
            }
            other => Self::One(Box::new(other), end),
        }
    }

    pub(crate) fn from_many(patterns: Box<[CasePattern]>, end: CaseEnd) -> Self {
        Self::Many(patterns, end)
    }

    pub(crate) fn end(&self) -> CaseEnd {
        match *self {
            Self::Star(end)
            | Self::ShortLiteral(_, end)
            | Self::LongLiteral(_, end)
            | Self::One(_, end)
            | Self::Many(_, end) => end,
        }
    }

    #[inline(always)]
    pub(crate) fn short_literal_misses(&self, value: &[u8]) -> bool {
        match self {
            Self::ShortLiteral(ShortCaseLiteral { len, bytes }, _) => {
                let len = usize::from(*len);
                value.len() != len
                    || (len > 0 && (bytes[0] != value[0] || bytes[len - 1] != value[len - 1]))
            }
            _ => false,
        }
    }

    pub(crate) fn literal(&self) -> Option<&str> {
        match self {
            Self::ShortLiteral(ShortCaseLiteral { len, bytes }, _) => {
                // SAFETY: bytes[..*len as usize] is populated from valid UTF-8 String.
                Some(unsafe { std::str::from_utf8_unchecked(&bytes[..*len as usize]) })
            }
            Self::LongLiteral(text, _) => Some(text),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn fixed_match(
        &self,
        value: &str,
        case_locale: impl FnOnce() -> Option<crate::session::CharacterLocale>,
    ) -> Option<bool> {
        if matches!(self, Self::Star(_)) {
            return Some(memchr::memchr(0, value.as_bytes()).is_none());
        }
        let text = self.literal()?;
        Some(if let Some(locale) = case_locale() {
            crate::pattern::folded_prefix(value, text, locale) == Some(value.len())
        } else {
            text == value && !value.as_bytes().contains(&0)
        })
    }

    pub(crate) fn patterns(&self) -> &[CasePattern] {
        match self {
            Self::One(pat, _) => std::slice::from_ref(pat),
            Self::Many(pats, _) => pats,
            Self::Star(_) | Self::ShortLiteral(..) | Self::LongLiteral(..) => &[],
        }
    }
}

#[derive(Debug)]
pub struct CaseArm {
    pub head: CaseArmHead,
    pub body: Box<[Statement]>,
}

#[cfg(all(test, target_pointer_width = "64"))]
const _: () = {
    assert!(std::mem::size_of::<CaseArmHead>() == 24);
    assert!(std::mem::size_of::<CaseArm>() == 40);
};

#[derive(Debug)]
pub struct FunctionDefinition {
    pub declaration_line: usize,
    pub location: Location,
    pub body: wrapper::FunctionBody,
    pub rendered_body: std::cell::OnceCell<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct ForClause {
    pub select: bool,
    pub header: Location,
    pub name: String,
    pub words: Option<Vec<Word>>,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone)]
pub struct ArithmeticForClause {
    pub init: String,
    pub condition: String,
    pub step: String,
    pub body: Vec<Statement>,
}

#[derive(Debug)]
pub struct CaseClause {
    pub header: Location,
    pub word: Word,
    pub arms: Box<[CaseArm]>,
}

pub type IfBranch = (Box<[Statement]>, Box<[Statement]>);

#[derive(Debug, Clone)]
pub struct IfClause {
    pub branches: Box<[IfBranch]>,
    pub otherwise: Box<[Statement]>,
}

#[derive(Debug, Clone)]
pub struct WhileClause {
    pub until: bool,
    pub condition: Box<[Statement]>,
    pub body: Box<[Statement]>,
}

#[derive(Debug, Clone)]
pub enum Command {
    Scalar(Box<(String, Word)>),
    LiteralAssignment(Box<str>, std::num::NonZeroU32),
    // The name (including any '+') is the verified prefix of the initializer's source.
    ArrayAssignment(usize, Box<(ArrayItems<Word>, Location)>),
    Simple(Box<[Word]>),
    Pipeline(Pipeline<Word>),
    Group(Box<[Statement]>),
    Timed { posix: bool, command: Box<Command> },
    Test(Box<Expr>),
    Arithmetic(Box<crate::arithmetic::Expression>),
    ForArithmetic(Box<ArithmeticForClause>),
    Subshell(Box<[Statement]>),
    Coprocess(Box<(Option<Word>, Command)>),
    Background(Box<[Statement]>),
    Case(Rc<CaseClause>),
    If(Box<IfClause>),
    While(Box<WhileClause>),
    For(Box<ForClause>),
    Function(Box<(String, Rc<FunctionDefinition>)>),
}

pub(super) fn visit_locations(body: &mut [Statement], visit: &impl Fn(&mut Location)) {
    fn command(node: &mut Command, visit: &impl Fn(&mut Location)) {
        match node {
            Command::Pipeline(stages) => {
                for stage in stages.iter_mut() {
                    if let Some(location) = stage.location.as_deref_mut() {
                        visit(location);
                    }
                    for (_, value) in &mut stage.assignments {
                        if let Assignment::Array(_, array) = value {
                            visit(&mut array.1);
                        }
                    }
                    if let Some(part) = stage.compound.as_mut().and_then(Rc::get_mut) {
                        command(part, visit);
                    }
                }
            }
            Command::Timed { command: part, .. } => command(part, visit),
            Command::Coprocess(pair) => command(&mut pair.1, visit),
            Command::Group(rows) | Command::Subshell(rows) | Command::Background(rows) => {
                visit_locations(rows, visit)
            }
            Command::For(clause) => {
                visit(&mut clause.header);
                visit_locations(&mut clause.body, visit);
            }
            Command::ForArithmetic(clause) => visit_locations(&mut clause.body, visit),
            Command::While(clause) => {
                visit_locations(&mut clause.condition, visit);
                visit_locations(&mut clause.body, visit);
            }
            Command::If(clause) => {
                for (condition, body) in clause.branches.iter_mut() {
                    visit_locations(condition, visit);
                    visit_locations(body, visit);
                }
                visit_locations(&mut clause.otherwise, visit);
            }
            Command::Case(clause) => {
                if let Some(clause) = Rc::get_mut(clause) {
                    visit(&mut clause.header);
                    for arm in &mut clause.arms {
                        visit_locations(&mut arm.body, visit);
                    }
                }
            }
            Command::ArrayAssignment(_, init) => visit(&mut init.1),
            // Nested function definitions have already compacted their own locations.
            Command::Function(_)
            | Command::Simple(_)
            | Command::Scalar(_)
            | Command::LiteralAssignment(..)
            | Command::Test(_)
            | Command::Arithmetic(_) => {}
        }
    }
    for row in body {
        visit(&mut row.location);
        command(&mut row.command, visit);
    }
}
