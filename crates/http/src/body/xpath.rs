//! XPath 1.0 over [`Tree`]. Differences from the standard:
//! - a name without a prefix also finds the elements of a default namespace, and `a:b` is compared
//!   as written, because there is nowhere to declare the prefixes; `*:b` takes any prefix;
//! - in HTML, names ignore case;
//! - there are no variables, and `id()`, `lang()` and the `namespace` axis are not supported.
use super::markup::{Kind, Tree};
use super::{Budget, Out};
use portopus_core::api::ApiLanguage;
use portopus_core::{Error, Result};

const MAX_DEPTH: usize = 64;

/// Returns the language of what was written.
pub(super) fn filter(
    text: &str,
    language: ApiLanguage,
    path: &str,
    pretty: bool,
    out: &mut Out,
) -> Result<ApiLanguage> {
    let html = language == ApiLanguage::Html;
    let expression = Parser::parse(path)?;
    let tree =
        Tree::parse(text, html).ok_or_else(|| Error::invalid("the body is too large to filter"))?;
    if !html && !tree.well_formed {
        return Err(Error::invalid("the body is not well-formed XML"));
    }
    let eval = Eval {
        tree: &tree,
        budget: Budget::new(),
    };
    let nodes = match eval.run(
        &expression,
        Context {
            node: 0,
            position: 1,
            size: 1,
        },
    )? {
        Value::Nodes(nodes) => nodes,
        other => {
            out.push(&eval.text(&other)?);
            return Ok(ApiLanguage::Text);
        }
    };
    let mut only_text = true;
    for (i, id) in nodes.iter().enumerate() {
        if out.full() {
            break;
        }
        if i > 0 {
            out.push("\n");
        }
        let node = &tree.nodes[*id as usize];
        match node.kind {
            Kind::Attribute | Kind::Text => out.push(&tree.content(*id)),
            _ => {
                only_text = false;
                if pretty {
                    let mut own = Out::new(out.limit);
                    tree.write(*id, &mut own);
                    out.push(&own.text);
                } else {
                    out.push(&tree.text[node.range.clone()]);
                }
            }
        }
    }
    Ok(if only_text {
        ApiLanguage::Text
    } else {
        language
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    Child,
    Descendant,
    DescendantOrSelf,
    Parent,
    Ancestor,
    AncestorOrSelf,
    Itself,
    Attribute,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
}

#[derive(Debug, Clone)]
enum Test {
    Any,
    Name(String),
    /// `*:name`
    Local(String),
    /// `prefix:*`
    Prefix(String),
    Node,
    Text,
    Comment,
    Instruction(Option<String>),
}

#[derive(Debug, Clone)]
struct Step {
    axis: Axis,
    test: Test,
    predicates: Vec<Expression>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Operator {
    Or,
    And,
    Equal,
    Different,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Union,
}

#[derive(Debug, Clone)]
enum Expression {
    Number(f64),
    Text(String),
    Binary(Operator, Box<(Expression, Expression)>),
    Negative(Box<Expression>),
    Call(Function, Vec<Expression>),
    Path {
        /// `None` starts at the current node.
        from: Option<Box<Expression>>,
        predicates: Vec<Expression>,
        steps: Vec<Step>,
    },
    Root,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Function {
    Last,
    Position,
    Count,
    LocalName,
    Name,
    NamespaceUri,
    String,
    Concat,
    StartsWith,
    Contains,
    SubstringBefore,
    SubstringAfter,
    Substring,
    StringLength,
    NormalizeSpace,
    Translate,
    Boolean,
    Not,
    True,
    False,
    Number,
    Sum,
    Floor,
    Ceiling,
    Round,
}

/// Name, function, and how many arguments it takes.
const FUNCTIONS: [(&str, Function, usize, usize); 25] = [
    ("last", Function::Last, 0, 0),
    ("position", Function::Position, 0, 0),
    ("count", Function::Count, 1, 1),
    ("local-name", Function::LocalName, 0, 1),
    ("name", Function::Name, 0, 1),
    ("namespace-uri", Function::NamespaceUri, 0, 1),
    ("string", Function::String, 0, 1),
    ("concat", Function::Concat, 2, 100),
    ("starts-with", Function::StartsWith, 2, 2),
    ("contains", Function::Contains, 2, 2),
    ("substring-before", Function::SubstringBefore, 2, 2),
    ("substring-after", Function::SubstringAfter, 2, 2),
    ("substring", Function::Substring, 2, 3),
    ("string-length", Function::StringLength, 0, 1),
    ("normalize-space", Function::NormalizeSpace, 0, 1),
    ("translate", Function::Translate, 3, 3),
    ("boolean", Function::Boolean, 1, 1),
    ("not", Function::Not, 1, 1),
    ("true", Function::True, 0, 0),
    ("false", Function::False, 0, 0),
    ("number", Function::Number, 0, 1),
    ("sum", Function::Sum, 1, 1),
    ("floor", Function::Floor, 1, 1),
    ("ceiling", Function::Ceiling, 1, 1),
    ("round", Function::Round, 1, 1),
];

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    Number(f64),
    Text(String),
    /// Punctuation, and the words that are operators in that place.
    Sign(&'static str),
    End,
}

const SIGNS: [&str; 22] = [
    "//", "::", "..", "!=", "<=", ">=", "/", ".", "@", "(", ")", "[", "]", ",", "|", "+", "-", "=",
    "<", ">", "*", "$",
];

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    depth: usize,
}

fn error(what: &str, column: usize) -> Error {
    Error::invalid(format!("invalid XPath: {what} at column {}", column + 1))
}

fn tokens(text: &str) -> Result<Vec<(Token, usize)>> {
    let mut out: Vec<(Token, usize)> = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let from = at;
        // After an operand, a name or "*" is an operator (XPath 1.0, 3.7).
        let after_operand = !matches!(
            out.last(),
            None | Some((
                Token::Sign(
                    "//" | "::"
                        | "!="
                        | "<="
                        | ">="
                        | "/"
                        | "@"
                        | "("
                        | "["
                        | ","
                        | "|"
                        | "+"
                        | "-"
                        | "="
                        | "<"
                        | ">"
                        | "multiply"
                        | "and"
                        | "or"
                        | "div"
                        | "mod"
                ),
                _
            ))
        );
        let digits = rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        let token = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if c == '"' || c == '\'' {
            let end = rest[1..]
                .find(c)
                .ok_or_else(|| error("text without end", from))?;
            at += end + 2;
            Token::Text(rest[1..=end].to_owned())
        } else if rest.bytes().take(2).any(|b| b.is_ascii_digit()) && digits > 0 {
            at += digits;
            Token::Number(
                rest[..digits]
                    .parse()
                    .map_err(|_| error("invalid number", from))?,
            )
        } else if c.is_alphabetic() || c == '_' {
            let mut end = 0;
            let mut chars = rest.char_indices().peekable();
            while let Some((i, c)) = chars.next() {
                // One colon is part of the name; two are an axis.
                let colon = c == ':'
                    && !rest[..i].contains(':')
                    && chars
                        .peek()
                        .is_some_and(|(_, n)| n.is_alphabetic() || matches!(n, '_' | '*'));
                if !(c.is_alphanumeric() || "_-.".contains(c) || colon) {
                    break;
                }
                end = i + c.len_utf8();
                if colon && rest[end..].starts_with('*') {
                    end += 1;
                    break;
                }
            }
            at += end;
            let name = &rest[..end];
            match ["and", "or", "div", "mod"].into_iter().find(|o| *o == name) {
                Some(operator) if after_operand => Token::Sign(operator),
                _ => Token::Name(name.to_owned()),
            }
        } else if let Some(name) = rest.strip_prefix("*:").filter(|_| !after_operand) {
            let end = name
                .find(|c: char| !(c.is_alphanumeric() || "_-.".contains(c)))
                .unwrap_or(name.len());
            at += end + 2;
            Token::Name(rest[..end + 2].to_owned())
        } else {
            let sign = SIGNS
                .into_iter()
                .find(|s| rest.starts_with(s))
                .ok_or_else(|| error("unexpected character", from))?;
            at += sign.len();
            Token::Sign(if sign == "*" && after_operand {
                "multiply"
            } else {
                sign
            })
        };
        out.push((token, from));
    }
    out.push((Token::End, text.len()));
    Ok(out)
}

impl Parser {
    fn parse(text: &str) -> Result<Expression> {
        let mut parser = Self {
            tokens: tokens(text)?,
            at: 0,
            depth: 0,
        };
        let expression = parser.binary(0)?;
        if *parser.peek() != Token::End {
            return Err(parser.error("unexpected text"));
        }
        Ok(expression)
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.at.min(self.tokens.len() - 1)].0
    }
    fn peek_after(&self) -> &Token {
        &self.tokens[(self.at + 1).min(self.tokens.len() - 1)].0
    }
    fn error(&self, what: &str) -> Error {
        error(what, self.tokens[self.at.min(self.tokens.len() - 1)].1)
    }
    fn eat(&mut self, sign: &str) -> bool {
        let found = matches!(self.peek(), Token::Sign(s) if *s == sign);
        self.at += usize::from(found);
        found
    }
    fn expect(&mut self, sign: &str) -> Result<()> {
        if self.eat(sign) {
            Ok(())
        } else {
            Err(self.error(&format!("expected \"{sign}\"")))
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expression> {
        const LEVELS: [&[(&str, Operator)]; 6] = [
            &[("or", Operator::Or)],
            &[("and", Operator::And)],
            &[("=", Operator::Equal), ("!=", Operator::Different)],
            &[
                ("<=", Operator::LessOrEqual),
                (">=", Operator::GreaterOrEqual),
                ("<", Operator::Less),
                (">", Operator::Greater),
            ],
            &[("+", Operator::Add), ("-", Operator::Subtract)],
            &[
                ("multiply", Operator::Multiply),
                ("div", Operator::Divide),
                ("mod", Operator::Remainder),
            ],
        ];
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        if level == 0 {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(self.error("too many levels"));
            }
        }
        let mut left = self.binary(level + 1)?;
        while let Some((_, operator)) = operators
            .iter()
            .find(|(sign, _)| matches!(self.peek(), Token::Sign(s) if s == sign))
        {
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = Expression::Binary(*operator, Box::new((left, right)));
        }
        if level == 0 {
            self.depth -= 1;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expression> {
        let mut negative = false;
        while self.eat("-") {
            negative = !negative;
        }
        let mut left = self.path()?;
        while self.eat("|") {
            let right = self.path()?;
            left = Expression::Binary(Operator::Union, Box::new((left, right)));
        }
        Ok(if negative {
            Expression::Negative(Box::new(left))
        } else {
            left
        })
    }

    fn path(&mut self) -> Result<Expression> {
        let mut steps = Vec::new();
        let from = match self.peek().clone() {
            Token::Sign("/") => {
                self.at += 1;
                if self.starts_step() {
                    steps.push(self.step()?);
                }
                Some(Expression::Root)
            }
            Token::Sign("//") => {
                self.at += 1;
                steps.push(anywhere());
                steps.push(self.step()?);
                Some(Expression::Root)
            }
            Token::Number(number) => {
                self.at += 1;
                Some(Expression::Number(number))
            }
            Token::Text(text) => {
                self.at += 1;
                Some(Expression::Text(text))
            }
            Token::Sign("(") => {
                self.at += 1;
                let inner = self.binary(0)?;
                self.expect(")")?;
                Some(inner)
            }
            Token::Name(name)
                if *self.peek_after() == Token::Sign("(")
                    && !matches!(
                        name.as_str(),
                        "node" | "text" | "comment" | "processing-instruction"
                    ) =>
            {
                Some(self.call(&name)?)
            }
            _ => {
                steps.push(self.step()?);
                None
            }
        };
        let filtered = steps.is_empty() && !matches!(from, Some(Expression::Root));
        let predicates = if filtered {
            self.predicates()?
        } else {
            Vec::new()
        };
        loop {
            if self.eat("//") {
                steps.push(anywhere());
            } else if !self.eat("/") {
                break;
            }
            steps.push(self.step()?);
        }
        Ok(match from {
            Some(from) if steps.is_empty() && predicates.is_empty() => from,
            from => Expression::Path {
                from: from.map(Box::new),
                predicates,
                steps,
            },
        })
    }

    fn call(&mut self, name: &str) -> Result<Expression> {
        let (_, function, min, max) = FUNCTIONS
            .into_iter()
            .find(|(n, ..)| *n == name)
            .ok_or_else(|| self.error(&format!("unknown function {name}()")))?;
        self.at += 1;
        self.expect("(")?;
        let mut arguments = Vec::new();
        if !self.eat(")") {
            loop {
                arguments.push(self.binary(0)?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        if !(min..=max).contains(&arguments.len()) {
            return Err(self.error(&format!("wrong number of arguments for {name}()")));
        }
        Ok(Expression::Call(function, arguments))
    }

    fn starts_step(&self) -> bool {
        matches!(
            self.peek(),
            Token::Name(_) | Token::Sign("." | ".." | "@" | "*")
        )
    }

    fn step(&mut self) -> Result<Step> {
        for (sign, axis) in [("..", Axis::Parent), (".", Axis::Itself)] {
            if self.eat(sign) {
                return Ok(Step {
                    axis,
                    test: Test::Node,
                    predicates: Vec::new(),
                });
            }
        }
        let mut axis = Axis::Child;
        if self.eat("@") {
            axis = Axis::Attribute;
        } else if let Token::Name(name) = self.peek().clone()
            && *self.peek_after() == Token::Sign("::")
        {
            axis = match name.as_str() {
                "child" => Axis::Child,
                "descendant" => Axis::Descendant,
                "descendant-or-self" => Axis::DescendantOrSelf,
                "parent" => Axis::Parent,
                "ancestor" => Axis::Ancestor,
                "ancestor-or-self" => Axis::AncestorOrSelf,
                "self" => Axis::Itself,
                "attribute" => Axis::Attribute,
                "following-sibling" => Axis::FollowingSibling,
                "preceding-sibling" => Axis::PrecedingSibling,
                "following" => Axis::Following,
                "preceding" => Axis::Preceding,
                _ => return Err(self.error("unknown axis")),
            };
            self.at += 2;
        }
        let test = if self.eat("*") {
            Test::Any
        } else if let Token::Name(name) = self.peek().clone() {
            self.at += 1;
            if self.eat("(") {
                let mut argument = None;
                if let Token::Text(text) = self.peek().clone() {
                    self.at += 1;
                    argument = Some(text);
                }
                self.expect(")")?;
                match name.as_str() {
                    "node" => Test::Node,
                    "text" => Test::Text,
                    "comment" => Test::Comment,
                    "processing-instruction" => Test::Instruction(argument),
                    _ => return Err(self.error("a function cannot be a step")),
                }
            } else if let Some(local) = name.strip_prefix("*:") {
                Test::Local(local.to_owned())
            } else if let Some(prefix) = name.strip_suffix(":*") {
                Test::Prefix(prefix.to_owned())
            } else {
                Test::Name(name)
            }
        } else {
            return Err(self.error("expected a name"));
        };
        Ok(Step {
            axis,
            test,
            predicates: self.predicates()?,
        })
    }

    fn predicates(&mut self) -> Result<Vec<Expression>> {
        let mut out = Vec::new();
        while self.eat("[") {
            out.push(self.binary(0)?);
            self.expect("]")?;
        }
        Ok(out)
    }
}

/// What `//` stands for.
fn anywhere() -> Step {
    Step {
        axis: Axis::DescendantOrSelf,
        test: Test::Node,
        predicates: Vec::new(),
    }
}

#[derive(Debug, Clone)]
enum Value {
    /// In document order.
    Nodes(Vec<u32>),
    Number(f64),
    Text(String),
    Bool(bool),
}

#[derive(Clone, Copy)]
struct Context {
    node: u32,
    position: usize,
    size: usize,
}

struct Eval<'a> {
    tree: &'a Tree<'a>,
    budget: Budget,
}

impl Eval<'_> {
    fn run(&self, expression: &Expression, at: Context) -> Result<Value> {
        self.budget.spend(1)?;
        Ok(match expression {
            Expression::Number(number) => Value::Number(*number),
            Expression::Text(text) => Value::Text(text.clone()),
            Expression::Root => Value::Nodes(vec![0]),
            Expression::Negative(inner) => Value::Number(-self.number(&self.run(inner, at)?)?),
            Expression::Binary(operator, sides) => {
                return self.binary(*operator, &sides.0, &sides.1, at);
            }
            Expression::Call(function, arguments) => return self.call(*function, arguments, at),
            Expression::Path {
                from,
                predicates,
                steps,
            } => {
                let start = match from {
                    None => vec![at.node],
                    Some(from) => match self.run(from, at)? {
                        Value::Nodes(nodes) => nodes,
                        _ => {
                            return Err(Error::invalid(
                                "invalid XPath: only nodes can have steps and predicates",
                            ));
                        }
                    },
                };
                let mut nodes = self.keep(start, predicates)?;
                for step in steps {
                    let mut next = Vec::new();
                    for node in &nodes {
                        let found = self.axis(step, *node)?;
                        next.extend(self.keep(found, &step.predicates)?);
                    }
                    if nodes.len() > 1
                        || matches!(
                            step.axis,
                            Axis::Ancestor
                                | Axis::AncestorOrSelf
                                | Axis::Preceding
                                | Axis::PrecedingSibling
                        )
                    {
                        next.sort_unstable();
                        next.dedup();
                    }
                    nodes = next;
                }
                Value::Nodes(nodes)
            }
        })
    }

    /// `nodes` in the order of the axis, which is the one of `position()`.
    fn keep(&self, mut nodes: Vec<u32>, predicates: &[Expression]) -> Result<Vec<u32>> {
        for predicate in predicates {
            let size = nodes.len();
            let mut kept = Vec::new();
            for (i, node) in nodes.into_iter().enumerate() {
                let position = i + 1;
                let value = self.run(
                    predicate,
                    Context {
                        node,
                        position,
                        size,
                    },
                )?;
                if match value {
                    Value::Number(number) => number == position as f64,
                    other => self.boolean(&other),
                } {
                    kept.push(node);
                }
            }
            nodes = kept;
        }
        Ok(nodes)
    }

    fn axis(&self, step: &Step, from: u32) -> Result<Vec<u32>> {
        let nodes = &self.tree.nodes;
        let mut out = Vec::new();
        let mut steps = 1;
        let mut take = |id: u32| {
            steps += 1;
            if self.fits(step, id) {
                out.push(id);
            }
        };
        let end = nodes[from as usize].end;
        let ancestors =
            || std::iter::successors(Some(from), |i| (*i != 0).then(|| nodes[*i as usize].parent));
        // Siblings, skipping what is inside each one.
        let siblings = |mut next: u32, end: u32, take: &mut dyn FnMut(u32)| {
            while next < end {
                take(next);
                next = nodes[next as usize].end;
            }
        };
        let is_attribute = nodes[from as usize].kind == Kind::Attribute;
        match step.axis {
            Axis::Itself => take(from),
            Axis::Child | Axis::Attribute => siblings(from + 1, end, &mut take),
            Axis::Descendant => (from + 1..end).for_each(take),
            Axis::DescendantOrSelf => (from..end).for_each(take),
            Axis::Parent => ancestors().skip(1).take(1).for_each(take),
            Axis::Ancestor => ancestors().skip(1).for_each(take),
            Axis::AncestorOrSelf => ancestors().for_each(take),
            Axis::FollowingSibling if !is_attribute && from != 0 => {
                let parent = nodes[from as usize].parent;
                siblings(end, nodes[parent as usize].end, &mut take);
            }
            Axis::PrecedingSibling if !is_attribute && from != 0 => {
                let parent = nodes[from as usize].parent;
                let mut all = Vec::new();
                siblings(parent + 1, from, &mut |id| all.push(id));
                all.into_iter().rev().for_each(take);
            }
            Axis::Following => (end..nodes.len() as u32).for_each(take),
            Axis::Preceding => (1..from)
                .rev()
                .filter(|id| nodes[*id as usize].end <= from)
                .for_each(take),
            Axis::FollowingSibling | Axis::PrecedingSibling => {}
        }
        self.budget.spend(steps)?;
        Ok(out)
    }

    fn fits(&self, step: &Step, id: u32) -> bool {
        let kind = self.tree.nodes[id as usize].kind;
        let principal = if step.axis == Axis::Attribute {
            Kind::Attribute
        } else {
            Kind::Element
        };
        // Attributes are only reached by their axis, and never the other way around.
        if kind == Kind::Other
            || (kind == Kind::Attribute
                && !matches!(
                    step.axis,
                    Axis::Attribute | Axis::Itself | Axis::AncestorOrSelf | Axis::DescendantOrSelf
                ))
            || (step.axis == Axis::Attribute && kind != Kind::Attribute)
        {
            return false;
        }
        let same = |a: &str, b: &str| a == b || (self.tree.html && a.eq_ignore_ascii_case(b));
        let name = || self.tree.name(id);
        match &step.test {
            Test::Node => kind != Kind::Attribute || step.axis != Axis::DescendantOrSelf,
            Test::Any => kind == principal,
            Test::Name(wanted) => kind == principal && same(name(), wanted),
            Test::Local(wanted) => kind == principal && same(local(name()), wanted),
            Test::Prefix(prefix) => {
                kind == principal && name().split_once(':').is_some_and(|(p, _)| same(p, prefix))
            }
            Test::Text => kind == Kind::Text,
            Test::Comment => kind == Kind::Comment,
            Test::Instruction(target) => {
                kind == Kind::Instruction && target.as_ref().is_none_or(|t| t == name())
            }
        }
    }

    fn string_of(&self, id: u32) -> Result<String> {
        let node = &self.tree.nodes[id as usize];
        if !matches!(node.kind, Kind::Element | Kind::Root) {
            return Ok(self.tree.content(id));
        }
        self.budget.spend((node.end - id) as usize)?;
        Ok((id + 1..node.end)
            .filter(|i| self.tree.nodes[*i as usize].kind == Kind::Text)
            .map(|i| self.tree.content(i))
            .collect())
    }

    fn text(&self, value: &Value) -> Result<String> {
        Ok(match value {
            Value::Text(text) => text.clone(),
            Value::Bool(value) => value.to_string(),
            Value::Number(number) if number.is_infinite() => if *number > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }
            .into(),
            // Also takes the sign from a negative zero.
            Value::Number(number) => (number + 0.0).to_string(),
            Value::Nodes(nodes) => match nodes.first() {
                Some(node) => self.string_of(*node)?,
                None => String::new(),
            },
        })
    }

    fn number(&self, value: &Value) -> Result<f64> {
        Ok(match value {
            Value::Number(number) => *number,
            Value::Bool(value) => f64::from(u8::from(*value)),
            other => to_number(&self.text(other)?),
        })
    }

    fn boolean(&self, value: &Value) -> bool {
        match value {
            Value::Bool(value) => *value,
            Value::Number(number) => *number != 0.0 && !number.is_nan(),
            Value::Text(text) => !text.is_empty(),
            Value::Nodes(nodes) => !nodes.is_empty(),
        }
    }

    fn binary(
        &self,
        operator: Operator,
        left: &Expression,
        right: &Expression,
        at: Context,
    ) -> Result<Value> {
        use Operator as O;
        let left = self.run(left, at)?;
        if let O::And | O::Or = operator {
            let left = self.boolean(&left);
            if left == (operator == O::Or) {
                return Ok(Value::Bool(left));
            }
            return Ok(Value::Bool(self.boolean(&self.run(right, at)?)));
        }
        let right = self.run(right, at)?;
        if operator == O::Union {
            let (Value::Nodes(mut all), Value::Nodes(others)) = (left, right) else {
                return Err(Error::invalid("invalid XPath: only nodes can be joined"));
            };
            all.extend(others);
            all.sort_unstable();
            all.dedup();
            return Ok(Value::Nodes(all));
        }
        if let O::Add | O::Subtract | O::Multiply | O::Divide | O::Remainder = operator {
            let (a, b) = (self.number(&left)?, self.number(&right)?);
            return Ok(Value::Number(match operator {
                O::Add => a + b,
                O::Subtract => a - b,
                O::Multiply => a * b,
                O::Divide => a / b,
                _ => a % b,
            }));
        }
        self.compare(operator, &left, &right).map(Value::Bool)
    }

    /// A set of nodes is compared through any of its members (XPath 1.0, 3.4).
    fn compare(&self, operator: Operator, left: &Value, right: &Value) -> Result<bool> {
        let equality = matches!(operator, Operator::Equal | Operator::Different);
        let expand = |value: &Value, other: &Value| -> Result<Option<Vec<Value>>> {
            match (value, other) {
                (Value::Nodes(_), Value::Bool(_)) => Ok(None),
                (Value::Nodes(nodes), _) => nodes
                    .iter()
                    .map(|n| self.string_of(*n).map(Value::Text))
                    .collect::<Result<_>>()
                    .map(Some),
                _ => Ok(None),
            }
        };
        let lefts = expand(left, right)?.unwrap_or_else(|| vec![left.clone()]);
        let rights = expand(right, left)?.unwrap_or_else(|| vec![right.clone()]);
        for a in &lefts {
            self.budget.spend(rights.len())?;
            for b in &rights {
                let holds = if equality {
                    let equal = match (a, b) {
                        (Value::Bool(_), _) | (_, Value::Bool(_)) => {
                            self.boolean(a) == self.boolean(b)
                        }
                        (Value::Number(_), _) | (_, Value::Number(_)) => {
                            self.number(a)? == self.number(b)?
                        }
                        _ => self.text(a)? == self.text(b)?,
                    };
                    equal == (operator == Operator::Equal)
                } else {
                    let (a, b) = (self.number(a)?, self.number(b)?);
                    match operator {
                        Operator::Less => a < b,
                        Operator::LessOrEqual => a <= b,
                        Operator::Greater => a > b,
                        _ => a >= b,
                    }
                };
                if holds {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn call(&self, function: Function, arguments: &[Expression], at: Context) -> Result<Value> {
        use Function as F;
        let arguments = arguments
            .iter()
            .map(|a| self.run(a, at))
            .collect::<Result<Vec<_>>>()?;
        // Without an argument, the current node.
        let first = arguments
            .first()
            .cloned()
            .unwrap_or_else(|| Value::Nodes(vec![at.node]));
        let text = |i: usize| arguments.get(i).map_or(Ok(String::new()), |a| self.text(a));
        let nodes = |value: &Value| match value {
            Value::Nodes(nodes) => Ok(nodes.clone()),
            _ => Err(Error::invalid("invalid XPath: the function needs nodes")),
        };
        let name = |value: &Value| -> Result<String> {
            Ok(nodes(value)?.first().map_or_else(String::new, |n| {
                match self.tree.nodes[*n as usize].kind {
                    Kind::Element | Kind::Attribute | Kind::Instruction => {
                        self.tree.name(*n).to_owned()
                    }
                    _ => String::new(),
                }
            }))
        };
        let round = |n: f64| (n + 0.5).floor();
        Ok(match function {
            F::Last => Value::Number(at.size as f64),
            F::Position => Value::Number(at.position as f64),
            F::Count => Value::Number(nodes(&first)?.len() as f64),
            F::Name => Value::Text(name(&first)?),
            F::LocalName => Value::Text(local(&name(&first)?).to_owned()),
            F::NamespaceUri => Value::Text(
                nodes(&first)?
                    .first()
                    .map_or_else(String::new, |n| self.namespace(*n)),
            ),
            F::String => Value::Text(self.text(&first)?),
            F::Concat => Value::Text(
                arguments
                    .iter()
                    .map(|a| self.text(a))
                    .collect::<Result<String>>()?,
            ),
            F::StartsWith => Value::Bool(text(0)?.starts_with(&text(1)?)),
            F::Contains => Value::Bool(text(0)?.contains(&text(1)?)),
            F::SubstringBefore => Value::Text(
                text(0)?
                    .split_once(&text(1)?)
                    .map_or_else(String::new, |(before, _)| before.to_owned()),
            ),
            F::SubstringAfter => Value::Text(
                text(0)?
                    .split_once(&text(1)?)
                    .map_or_else(String::new, |(_, after)| after.to_owned()),
            ),
            F::Substring => {
                let start = round(self.number(&arguments[1])?);
                let end = match arguments.get(2) {
                    Some(size) => start + round(self.number(size)?),
                    None => f64::INFINITY,
                };
                Value::Text(
                    text(0)?
                        .chars()
                        .enumerate()
                        .filter(|(i, _)| {
                            let i = (*i + 1) as f64;
                            i >= start && i < end
                        })
                        .map(|(_, c)| c)
                        .collect(),
                )
            }
            F::StringLength => Value::Number(self.text(&first)?.chars().count() as f64),
            F::NormalizeSpace => Value::Text(
                self.text(&first)?
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            F::Translate => {
                let from: Vec<char> = text(1)?.chars().collect();
                let to: Vec<char> = text(2)?.chars().collect();
                Value::Text(
                    text(0)?
                        .chars()
                        .filter_map(|c| match from.iter().position(|f| *f == c) {
                            Some(i) => to.get(i).copied(),
                            None => Some(c),
                        })
                        .collect(),
                )
            }
            F::Boolean => Value::Bool(self.boolean(&first)),
            F::Not => Value::Bool(!self.boolean(&first)),
            F::True => Value::Bool(true),
            F::False => Value::Bool(false),
            F::Number => Value::Number(self.number(&first)?),
            F::Sum => {
                let mut sum = 0.0;
                for node in nodes(&first)? {
                    sum += to_number(&self.string_of(node)?);
                }
                Value::Number(sum)
            }
            F::Floor => Value::Number(self.number(&first)?.floor()),
            F::Ceiling => Value::Number(self.number(&first)?.ceil()),
            F::Round => Value::Number(round(self.number(&first)?)),
        })
    }

    fn namespace(&self, id: u32) -> String {
        let nodes = &self.tree.nodes;
        let (attribute, mut element) = match nodes[id as usize].kind {
            Kind::Attribute => (true, nodes[id as usize].parent),
            Kind::Element => (false, id),
            _ => return String::new(),
        };
        let declared = match self.tree.name(id).split_once(':') {
            Some((prefix, _)) => format!("xmlns:{prefix}"),
            None if attribute => return String::new(),
            None => "xmlns".to_owned(),
        };
        while element != 0 {
            let found = (element + 1..nodes[element as usize].end)
                .take_while(|i| nodes[*i as usize].kind == Kind::Attribute)
                .find(|i| self.tree.name(*i) == declared);
            if let Some(found) = found {
                return self.tree.content(found);
            }
            element = nodes[element as usize].parent;
        }
        String::new()
    }
}

fn local(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

/// Unlike Rust, there is no exponent, no plus sign and no infinity.
fn to_number(text: &str) -> f64 {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOKS: &str = r#"<?xml version="1.0"?><shop xmlns="urn:s" xmlns:x="urn:x"><!-- c --><book id="1" lang="en"><title>One &amp; <i>only</i></title><price>10</price></book><book id="2"><title>Two</title><price>20.50</price></book><x:book id="3"><title><![CDATA[<Three>]]></title></x:book></shop>"#;

    fn run(text: &str, language: ApiLanguage, path: &str) -> Result<String> {
        let mut out = Out::new(10_000);
        filter(text, language, path, false, &mut out)?;
        Ok(out.finish().0)
    }

    #[test]
    fn finds_in_xml() {
        for (path, found) in [
            ("/shop/book[1]/title/text()", "One & "),
            ("//book/@id", "1\n2"),
            ("//*:book/@id", "1\n2\n3"),
            ("//x:*/title", "<title><![CDATA[<Three>]]></title>"),
            ("string(//x:book)", "<Three>"),
            ("//book[price > 15]/title", "<title>Two</title>"),
            ("//book[last()]/@id", "2"),
            ("//book[@lang='en' and not(@x)]/price", "<price>10</price>"),
            ("count(//title) * 2 - 1", "5"),
            ("sum(//price) div 2", "15.25"),
            ("//price/../@id", "1\n2"),
            ("//book[2]/preceding-sibling::*[1]/@id", "1"),
            ("//book[1]/following-sibling::node()/@id", "2\n3"),
            ("//i/ancestor::*[2]/@id", "1"),
            (
                "//i/following::price",
                "<price>10</price>\n<price>20.50</price>",
            ),
            ("(//price)[2]", "<price>20.50</price>"),
            (
                "//title[contains(., 'T')] | //i",
                "<i>only</i>\n<title>Two</title>\n<title><![CDATA[<Three>]]></title>",
            ),
            ("normalize-space(' a  b ')", "a b"),
            ("translate('bar','abc','AB')", "BAr"),
            ("substring('12345', 1.5, 2.6)", "234"),
            (
                "concat(name(/*), '-', local-name(//x:book), namespace-uri(//x:book))",
                "shop-bookurn:x",
            ),
            ("//comment()", "<!-- c -->"),
            ("//missing", ""),
            ("//book[@id != 1]/@id", "2"),
            ("1 div 0", "Infinity"),
            ("7 mod 4 = 3", "true"),
        ] {
            assert_eq!(run(BOOKS, ApiLanguage::Xml, path).unwrap(), found, "{path}");
        }
    }

    #[test]
    fn finds_in_html() {
        let page = "<!doctype html><BODY><ul><li class=a>1<li>2</ul><p>x<br>y</body>";
        assert_eq!(
            run(page, ApiLanguage::Html, "//li[@class='a']/text()").unwrap(),
            "1"
        );
        assert_eq!(
            run(page, ApiLanguage::Html, "string(//body/p)").unwrap(),
            "xy"
        );
    }

    #[test]
    fn invalid_expressions() {
        for path in [
            "", "/a[", "//", "a b", "foo()", "count()", "a::b", "1 +", "'x", "$v", "count(1)",
            "'a'/b", "a!",
        ] {
            assert!(run(BOOKS, ApiLanguage::Xml, path).is_err(), "{path}");
        }
        assert!(run("<a>", ApiLanguage::Xml, "//a").is_err());
        assert!(run(BOOKS, ApiLanguage::Xml, &"(".repeat(5000)).is_err());
    }
}
