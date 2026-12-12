//! Script variables: a store shared by every group of a run, and the small
//! expression language of the Python version (a safe subset of Python):
//!
//!     count + 1     "done"     score >= 10 and not paused
//!     hp * 2 % 7    min(a, b)  randint(1, 6)  text + "!"   a if b else c
//!
//! A name never set reads as 0. Text that is not an expression at all
//! (`hello world`) is taken literally, so plain words still work as values.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Val {
    fn number(&self) -> Option<f64> {
        match self {
            Val::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Val::Int(i) => Some(*i as f64),
            Val::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn is_int_like(&self) -> bool {
        matches!(self, Val::Int(_) | Val::Bool(_))
    }

    fn as_int(&self) -> Option<i64> {
        match self {
            Val::Bool(b) => Some(*b as i64),
            Val::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// Python truthiness of an evaluated value.
    fn truth(&self) -> bool {
        match self {
            Val::None => false,
            Val::Bool(b) => *b,
            Val::Int(i) => *i != 0,
            Val::Float(f) => *f != 0.0,
            Val::Str(s) => !s.is_empty(),
        }
    }

    /// Python `str()` (used when joining text and by `str()`).
    fn py_str(&self) -> String {
        match self {
            Val::None => "None".into(),
            Val::Bool(b) => if *b { "True" } else { "False" }.into(),
            Val::Int(i) => i.to_string(),
            Val::Float(f) => float_repr(*f),
            Val::Str(s) => s.clone(),
        }
    }
}

fn float_repr(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

/// How `{name}` and the console show a value: whole floats without `.0`.
pub fn text(value: &Val) -> String {
    match value {
        Val::Float(f) if f.fract() == 0.0 && f.abs() < 1e16 => format!("{}", *f as i64),
        other => other.py_str(),
    }
}

/// Console form: text quoted, numbers plain.
pub fn display(value: &Val) -> String {
    match value {
        Val::Str(s) => format!("\"{s}\""),
        other => text(other),
    }
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&text(self))
    }
}

/// True / false of a stored value: "false", "0", "" and 0 are false.
pub fn truthy(value: &Val) -> bool {
    match value {
        Val::Str(s) => !matches!(s.trim().to_lowercase().as_str(), "" | "0" | "false" | "no" | "off"),
        other => other.truth(),
    }
}

/// Thread-safe name -> value mapping shared by every group of a run.
#[derive(Default)]
pub struct Store {
    values: Mutex<HashMap<String, Val>>,
}

impl Store {
    /// Hold while reading and then writing (`count = count + 1` from two groups).
    pub fn lock(&self) -> MutexGuard<'_, HashMap<String, Val>> {
        self.values.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn get(&self, name: &str) -> Option<Val> {
        self.lock().get(name).cloned()
    }
    pub fn set(&self, name: &str, value: Val) {
        self.lock().insert(name.to_string(), value);
    }
    pub fn toggle(&self, name: &str) -> bool {
        let mut values = self.lock();
        let value = !values.get(name).map(truthy).unwrap_or(false);
        values.insert(name.to_string(), Val::Bool(value));
        value
    }
    pub fn snapshot(&self) -> HashMap<String, Val> {
        self.lock().clone()
    }
    pub fn clear(&self) {
        self.lock().clear();
    }
}

#[derive(Debug)]
pub struct ExprError(pub String);

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

type Res = Result<Val, ExprError>;

fn err<T>(message: impl Into<String>) -> Result<T, ExprError> {
    Err(ExprError(message.into()))
}

const FUNCTIONS: [&str; 9] = ["int", "float", "str", "round", "abs", "min", "max", "len", "randint"];
const CONSTANTS: [&str; 5] = ["True", "False", "true", "false", "None"];

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c == '_' || c.is_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c == '_' || c.is_alphanumeric())
        && !CONSTANTS.contains(&name)
        && !FUNCTIONS.contains(&name)
        && !KEYWORDS.contains(&name)
}

const KEYWORDS: [&str; 6] = ["and", "or", "not", "if", "else", "in"];

// ---------------------------------------------------------------------------
// parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(Val),
    Str(String),
    Name(String),
    Op(&'static str),
}

fn tokenize(source: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = source.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    const OPS: [&str; 20] =
        ["**", "//", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "<", ">", "(", ")", ",", "=", "[", "]", "."];
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let literal: String = chars[start..i].iter().filter(|c| **c != '_').collect();
            if i < chars.len() && (chars[i].is_alphabetic() || chars[i] == '_') {
                return None; // "3abc"
            }
            if literal.contains(['.', 'e', 'E']) {
                out.push(Tok::Num(Val::Float(literal.parse().ok()?)));
            } else {
                out.push(Tok::Num(match literal.parse::<i64>() {
                    Ok(v) => Val::Int(v),
                    Err(_) => Val::Float(literal.parse().ok()?),
                }));
            }
        } else if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            loop {
                let ch = *chars.get(i)?;
                i += 1;
                if ch == quote {
                    break;
                }
                if ch == '\\' {
                    let next = *chars.get(i)?;
                    i += 1;
                    s.push(match next {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                } else {
                    s.push(ch);
                }
            }
            out.push(Tok::Str(s));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Name(chars[start..i].iter().collect()));
        } else {
            let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
            let op = OPS.iter().find(|op| rest.starts_with(**op))?;
            out.push(Tok::Op(op));
            i += op.chars().count();
        }
    }
    Some(out)
}

#[derive(Clone, Debug)]
enum Expr {
    Lit(Val),
    Name(String),
    Unary(&'static str, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Compare(Box<Expr>, Vec<(&'static str, Expr)>),
    IfExp(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>, Vec<(String, Expr)>),
    /// something Python parses but this language refuses (a[0], a.b)
    Unsupported(&'static str),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }
    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Tok::Name(n)) if n == word)
    }
    fn eat_op(&mut self, op: &str) -> bool {
        if self.is_op(op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn eat_word(&mut self, word: &str) -> bool {
        if self.is_word(word) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Option<Expr> {
        let body = self.or()?;
        if self.eat_word("if") {
            let test = self.or()?;
            if !self.eat_word("else") {
                return None;
            }
            let orelse = self.expr()?;
            return Some(Expr::IfExp(Box::new(test), Box::new(body), Box::new(orelse)));
        }
        Some(body)
    }
    fn or(&mut self) -> Option<Expr> {
        let first = self.and()?;
        let mut items = vec![first];
        while self.eat_word("or") {
            items.push(self.and()?);
        }
        Some(if items.len() == 1 { items.pop().unwrap() } else { Expr::Or(items) })
    }
    fn and(&mut self) -> Option<Expr> {
        let first = self.not()?;
        let mut items = vec![first];
        while self.eat_word("and") {
            items.push(self.not()?);
        }
        Some(if items.len() == 1 { items.pop().unwrap() } else { Expr::And(items) })
    }
    fn not(&mut self) -> Option<Expr> {
        if self.eat_word("not") {
            return Some(Expr::Unary("not", Box::new(self.not()?)));
        }
        self.compare()
    }
    fn compare(&mut self) -> Option<Expr> {
        let left = self.sum()?;
        let mut rest = vec![];
        loop {
            let op = match self.peek() {
                Some(Tok::Op(o)) if ["==", "!=", "<", "<=", ">", ">="].contains(o) => *o,
                Some(Tok::Name(n)) if n == "in" || n == "is" => {
                    self.pos += 1;
                    return Some(Expr::Unsupported("comparison"));
                }
                _ => break,
            };
            self.pos += 1;
            rest.push((op, self.sum()?));
        }
        Some(if rest.is_empty() { left } else { Expr::Compare(Box::new(left), rest) })
    }
    fn sum(&mut self) -> Option<Expr> {
        let mut left = self.term()?;
        loop {
            let op = if self.eat_op("+") {
                "+"
            } else if self.eat_op("-") {
                "-"
            } else {
                break;
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.term()?));
        }
        Some(left)
    }
    fn term(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = ["*", "//", "/", "%"].into_iter().find(|op| self.is_op(op));
            let Some(op) = op else { break };
            self.pos += 1;
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
        Some(left)
    }
    fn unary(&mut self) -> Option<Expr> {
        if self.eat_op("-") {
            return Some(Expr::Unary("-", Box::new(self.unary()?)));
        }
        if self.eat_op("+") {
            return Some(Expr::Unary("+", Box::new(self.unary()?)));
        }
        self.power()
    }
    fn power(&mut self) -> Option<Expr> {
        let base = self.atom()?;
        if self.eat_op("**") {
            // right-associative, and binds tighter than a unary minus on its left
            return Some(Expr::Bin("**", Box::new(base), Box::new(self.unary()?)));
        }
        Some(base)
    }
    fn atom(&mut self) -> Option<Expr> {
        let tok = self.peek()?.clone();
        self.pos += 1;
        let mut node = match tok {
            Tok::Num(v) => Expr::Lit(v),
            Tok::Str(mut s) => {
                // adjacent string literals concatenate, as in Python
                while let Some(Tok::Str(next)) = self.peek().cloned() {
                    s.push_str(&next);
                    self.pos += 1;
                }
                Expr::Lit(Val::Str(s))
            }
            Tok::Name(name) => {
                if KEYWORDS.contains(&name.as_str()) {
                    return None;
                }
                if self.eat_op("(") {
                    let (args, kwargs) = self.arguments()?;
                    Expr::Call(name, args, kwargs)
                } else {
                    Expr::Name(name)
                }
            }
            Tok::Op("(") => {
                if self.eat_op(")") {
                    Expr::Unsupported("tuple")
                } else {
                    let inner = self.expr()?;
                    if self.eat_op(",") {
                        // a tuple: parse the rest so the syntax is still checked
                        while !self.is_op(")") {
                            self.expr()?;
                            if !self.eat_op(",") {
                                break;
                            }
                        }
                        if !self.eat_op(")") {
                            return None;
                        }
                        Expr::Unsupported("tuple")
                    } else {
                        if !self.eat_op(")") {
                            return None;
                        }
                        inner
                    }
                }
            }
            Tok::Op("[") => {
                while !self.is_op("]") {
                    self.expr()?;
                    if !self.eat_op(",") {
                        break;
                    }
                }
                if !self.eat_op("]") {
                    return None;
                }
                Expr::Unsupported("list")
            }
            _ => return None,
        };
        // subscripts / attributes parse in Python but are not allowed here
        loop {
            if self.eat_op("[") {
                self.expr()?;
                if !self.eat_op("]") {
                    return None;
                }
                node = Expr::Unsupported("subscript");
            } else if self.eat_op(".") {
                match self.peek() {
                    Some(Tok::Name(_)) => self.pos += 1,
                    _ => return None,
                }
                node = Expr::Unsupported("attribute");
            } else if self.is_op("(") && matches!(node, Expr::Unsupported(_)) {
                self.pos += 1;
                self.arguments()?;
                node = Expr::Unsupported("call");
            } else {
                break;
            }
        }
        Some(node)
    }
    /// after `(`: positional and keyword arguments, up to and including `)`
    fn arguments(&mut self) -> Option<(Vec<Expr>, Vec<(String, Expr)>)> {
        let mut args = vec![];
        let mut kwargs = vec![];
        while !self.is_op(")") {
            if let (Some(Tok::Name(name)), Some(Tok::Op("="))) =
                (self.toks.get(self.pos).cloned(), self.toks.get(self.pos + 1).cloned())
            {
                self.pos += 2;
                kwargs.push((name, self.expr()?));
            } else {
                if !kwargs.is_empty() {
                    return None; // positional after keyword
                }
                args.push(self.expr()?);
            }
            if !self.eat_op(",") {
                break;
            }
        }
        if !self.eat_op(")") {
            return None;
        }
        Some((args, kwargs))
    }
}

fn parse(source: &str) -> Option<Expr> {
    let toks = tokenize(source)?;
    let mut parser = Parser { toks, pos: 0 };
    let expr = parser.expr()?;
    if parser.pos != parser.toks.len() {
        return None;
    }
    Some(expr)
}

// ---------------------------------------------------------------------------
// evaluation
// ---------------------------------------------------------------------------

/// Value of an expression; plain words that do not parse stay as text.
pub fn evaluate(source: &str, store: &Store) -> Res {
    let source = source.trim();
    if source.is_empty() {
        return Ok(Val::Str(String::new()));
    }
    match parse(source) {
        Some(expr) => eval(&expr, &|name| store.get(name)),
        None => Ok(Val::Str(source.to_string())),
    }
}

/// Like `evaluate`, reading from an already-locked map (Calculate holds the
/// lock while it reads and writes).
pub fn evaluate_in(source: &str, values: &HashMap<String, Val>) -> Res {
    let source = source.trim();
    if source.is_empty() {
        return Ok(Val::Str(String::new()));
    }
    match parse(source) {
        Some(expr) => eval(&expr, &|name| values.get(name).cloned()),
        None => Ok(Val::Str(source.to_string())),
    }
}

fn eval(node: &Expr, get: &dyn Fn(&str) -> Option<Val>) -> Res {
    match node {
        Expr::Lit(v) => Ok(v.clone()),
        Expr::Name(name) => Ok(match name.as_str() {
            "True" | "true" => Val::Bool(true),
            "False" | "false" => Val::Bool(false),
            "None" => Val::None,
            _ => get(name).unwrap_or(Val::Int(0)),
        }),
        Expr::Unary(op, inner) => {
            let value = eval(inner, get)?;
            match *op {
                "not" => Ok(Val::Bool(!value.truth())),
                "-" => match value {
                    Val::Float(f) => Ok(Val::Float(-f)),
                    other => match other.as_int() {
                        Some(i) => Ok(Val::Int(-i)),
                        None => err("bad operand type for unary -"),
                    },
                },
                _ => match value {
                    Val::Bool(b) => Ok(Val::Int(b as i64)),
                    v @ (Val::Int(_) | Val::Float(_)) => Ok(v),
                    _ => err("bad operand type for unary +"),
                },
            }
        }
        Expr::And(items) => {
            for item in items {
                if !eval(item, get)?.truth() {
                    return Ok(Val::Bool(false));
                }
            }
            Ok(Val::Bool(true))
        }
        Expr::Or(items) => {
            let mut any = false;
            for item in items {
                any |= eval(item, get)?.truth();
            }
            Ok(Val::Bool(any))
        }
        Expr::Compare(left, rest) => {
            let mut left = eval(left, get)?;
            for (op, right) in rest {
                let right = eval(right, get)?;
                if !compare(&left, op, &right) {
                    return Ok(Val::Bool(false));
                }
                left = right;
            }
            Ok(Val::Bool(true))
        }
        Expr::IfExp(test, body, orelse) => {
            if eval(test, get)?.truth() {
                eval(body, get)
            } else {
                eval(orelse, get)
            }
        }
        Expr::Bin(op, left, right) => {
            let left = eval(left, get)?;
            let right = eval(right, get)?;
            binary(op, left, right)
        }
        Expr::Call(name, args, kwargs) => {
            if !FUNCTIONS.contains(&name.as_str()) || !kwargs.is_empty() {
                return err(format!("not allowed: Call {name}"));
            }
            let values = args.iter().map(|a| eval(a, get)).collect::<Result<Vec<_>, _>>()?;
            call(name, values)
        }
        Expr::Unsupported(kind) => err(format!("not allowed: {kind}")),
    }
}

fn binary(op: &str, left: Val, right: Val) -> Res {
    if op == "+" && (matches!(left, Val::Str(_)) || matches!(right, Val::Str(_))) {
        return Ok(Val::Str(format!("{}{}", text(&left), text(&right))));
    }
    if op == "*" {
        // Python repeats text: "ab" * 2
        match (&left, &right) {
            (Val::Str(s), n) | (n, Val::Str(s)) if n.as_int().is_some() => {
                return Ok(Val::Str(s.repeat(n.as_int().unwrap().max(0) as usize)));
            }
            _ => {}
        }
    }
    let (Some(a), Some(b)) = (left.number(), right.number()) else {
        return err(format!(
            "unsupported operand type(s) for {op}: '{}' and '{}'",
            type_name(&left),
            type_name(&right)
        ));
    };
    let ints = left.is_int_like() && right.is_int_like();
    let (x, y) = (left.as_int().unwrap_or(0), right.as_int().unwrap_or(0));
    match op {
        "+" if ints => Ok(x.checked_add(y).map(Val::Int).unwrap_or(Val::Float(a + b))),
        "-" if ints => Ok(x.checked_sub(y).map(Val::Int).unwrap_or(Val::Float(a - b))),
        "*" if ints => Ok(x.checked_mul(y).map(Val::Int).unwrap_or(Val::Float(a * b))),
        "+" => Ok(Val::Float(a + b)),
        "-" => Ok(Val::Float(a - b)),
        "*" => Ok(Val::Float(a * b)),
        "/" => {
            if b == 0.0 {
                err("division by zero")
            } else {
                Ok(Val::Float(a / b))
            }
        }
        "//" => {
            if b == 0.0 {
                err("division by zero")
            } else if ints {
                // Python floors toward minus infinity
                Ok(Val::Int(x / y - if x % y != 0 && ((x < 0) != (y < 0)) { 1 } else { 0 }))
            } else {
                Ok(Val::Float((a / b).floor()))
            }
        }
        "%" => {
            if b == 0.0 {
                err("division by zero")
            } else if ints {
                Ok(Val::Int(((x % y) + y) % y))
            } else {
                Ok(Val::Float(a - b * (a / b).floor()))
            }
        }
        "**" => {
            if b.abs() > 64.0 {
                return err("exponent too large");
            }
            if ints && y >= 0 {
                Ok(x.checked_pow(y as u32).map(Val::Int).unwrap_or(Val::Float(a.powf(b))))
            } else {
                Ok(Val::Float(a.powf(b)))
            }
        }
        _ => err(format!("unknown operator {op}")),
    }
}

fn type_name(value: &Val) -> &'static str {
    match value {
        Val::None => "NoneType",
        Val::Bool(_) => "bool",
        Val::Int(_) => "int",
        Val::Float(_) => "float",
        Val::Str(_) => "str",
    }
}

fn call(name: &str, args: Vec<Val>) -> Res {
    let arity = |n: usize| -> Result<(), ExprError> {
        if args.len() != n { err(format!("{name}() takes {n} argument(s)")) } else { Ok(()) }
    };
    match name {
        "int" => {
            arity(1)?;
            match &args[0] {
                Val::Str(s) => s.trim().parse::<i64>().map(Val::Int).or_else(|_| {
                    err(format!("invalid literal for int() with base 10: '{s}'"))
                }),
                Val::Float(f) => Ok(Val::Int(f.trunc() as i64)),
                other => other.as_int().map(Val::Int).ok_or_else(|| ExprError("int() argument".into())),
            }
        }
        "float" => {
            arity(1)?;
            match &args[0] {
                Val::Str(s) => s
                    .trim()
                    .parse::<f64>()
                    .map(Val::Float)
                    .or_else(|_| err(format!("could not convert string to float: '{s}'"))),
                other => other.number().map(Val::Float).ok_or_else(|| ExprError("float() argument".into())),
            }
        }
        "str" => {
            arity(1)?;
            Ok(Val::Str(args[0].py_str()))
        }
        "abs" => {
            arity(1)?;
            match &args[0] {
                Val::Float(f) => Ok(Val::Float(f.abs())),
                other => other.as_int().map(|i| Val::Int(i.abs())).ok_or_else(|| ExprError("bad operand for abs()".into())),
            }
        }
        "round" => {
            let Some(x) = args.first().and_then(Val::number) else { return err("round() needs a number") };
            match args.get(1) {
                None => Ok(Val::Int(round_half_even(x) as i64)),
                Some(n) => {
                    let n = n.as_int().unwrap_or(0) as i32;
                    let factor = 10f64.powi(n);
                    let rounded = round_half_even(x * factor) / factor;
                    Ok(if args[0].is_int_like() { Val::Int(rounded as i64) } else { Val::Float(rounded) })
                }
            }
        }
        "min" | "max" => {
            if args.is_empty() {
                return err(format!("{name} expected at least 1 argument"));
            }
            let mut best = args[0].clone();
            for value in &args[1..] {
                let better = if name == "min" { compare(value, "<", &best) } else { compare(value, ">", &best) };
                if better {
                    best = value.clone();
                }
            }
            Ok(best)
        }
        "len" => {
            arity(1)?;
            match &args[0] {
                Val::Str(s) => Ok(Val::Int(s.chars().count() as i64)),
                other => err(format!("object of type '{}' has no len()", type_name(other))),
            }
        }
        "randint" => {
            arity(2)?;
            let (Some(a), Some(b)) = (args[0].as_int(), args[1].as_int()) else {
                return err("randint() needs whole numbers");
            };
            if a > b {
                return err(format!("empty range in randrange({a}, {})", b + 1));
            }
            Ok(Val::Int(rand::random_range(a..=b)))
        }
        _ => err(format!("not allowed: Call {name}")),
    }
}

fn round_half_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 { 2.0 * (x / 2.0).round() } else { r }
}

/// Numbers written as text count as numbers.
pub fn coerce(value: Val) -> Val {
    if let Val::Str(s) = &value {
        if let Ok(number) = s.trim().parse::<f64>() {
            if !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("nan") && !s.trim().to_lowercase().contains("inf") {
                return if number.fract() == 0.0 && number.abs() < 1e15 {
                    Val::Int(number as i64)
                } else {
                    Val::Float(number)
                };
            }
        }
    }
    value
}

/// Compare, treating "5" and 5 alike; mismatched kinds compare as text.
pub fn compare(left: &Val, op: &str, right: &Val) -> bool {
    let (left, right) = (coerce(left.clone()), coerce(right.clone()));
    use std::cmp::Ordering::*;
    let ordering = match (left.number(), right.number()) {
        (Some(a), Some(b)) => a.partial_cmp(&b),
        _ => match (&left, &right) {
            (Val::Str(a), Val::Str(b)) => Some(a.cmp(b)),
            _ => {
                if op == "==" {
                    return left == right;
                }
                if op == "!=" {
                    return left != right;
                }
                Some(text(&left).cmp(&text(&right)))
            }
        },
    };
    let Some(ordering) = ordering else { return op == "!=" };
    match op {
        "==" => ordering == Equal,
        "!=" => ordering != Equal,
        ">" => ordering == Greater,
        ">=" => ordering != Less,
        "<" => ordering == Less,
        "<=" => ordering != Greater,
        _ => false,
    }
}

/// `left op right` for the Calculate block (+ also joins text).
pub fn calculate(left: Val, op: &str, right: Val) -> Res {
    let (left, right) = (coerce(left), coerce(right));
    if op == "+" && (matches!(left, Val::Str(_)) || matches!(right, Val::Str(_))) {
        return Ok(Val::Str(format!("{}{}", text(&left), text(&right))));
    }
    if matches!(left, Val::Str(_)) || matches!(right, Val::Str(_)) {
        return err(format!("cannot calculate {} {op} {}", display(&left), display(&right)));
    }
    let symbol = match op {
        "×" => "*",
        "÷" => "/",
        "+" | "-" | "%" => op,
        _ => return err(format!("unknown operator {op}")),
    };
    let value = binary(symbol, left, right)?;
    Ok(match value {
        Val::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => Val::Int(f as i64),
        other => other,
    })
}

/// `"a = 1, b = count + 1"` -> `[("a", 1), ("b", <count + 1>)]`.
pub fn assignments(source: &str, store: &Store) -> Result<Vec<(String, Val)>, ExprError> {
    let source = source.trim();
    if source.is_empty() {
        return Ok(vec![]);
    }
    let parsed = tokenize(&format!("f({source})")).and_then(|toks| {
        let mut parser = Parser { toks, pos: 2 };
        let result = parser.arguments()?;
        (parser.pos == parser.toks.len()).then_some(result)
    });
    let Some((args, kwargs)) = parsed else {
        return err("arguments must look like name = value, name = value");
    };
    if !args.is_empty() {
        return err("arguments must look like name = value");
    }
    let mut out = vec![];
    for (name, expr) in kwargs {
        if !valid_name(&name) {
            return err(format!("“{name}” is not a valid variable name"));
        }
        out.push((name, eval(&expr, &|n| store.get(n))?));
    }
    Ok(out)
}

/// `{name}` -> the variable's value; unknown names stay.
pub fn expand(source: &str, store: &Store) -> String {
    if !source.contains('{') {
        return source.to_string();
    }
    let values = store.snapshot();
    let mut out = String::new();
    let mut rest = source;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if !after[..close].is_empty() && after[..close].chars().all(|c| c == '_' || c.is_alphanumeric()) => {
                let name = &after[..close];
                match values.get(name) {
                    Some(value) => out.push_str(&text(value)),
                    None => out.push_str(&rest[open..open + close + 2]),
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(source: &str, store: &Store) -> Val {
        evaluate(source, store).unwrap()
    }

    #[test]
    fn expressions() {
        let store = Store::default();
        store.set("count", Val::Int(4));
        store.set("name", Val::Str("boss".into()));
        assert_eq!(ev("count + 1", &store), Val::Int(5));
        assert_eq!(ev("count / 2", &store), Val::Float(2.0));
        assert_eq!(ev("-7 // 2", &store), Val::Int(-4));
        assert_eq!(ev("-7 % 3", &store), Val::Int(2));
        assert_eq!(ev("-2 ** 2", &store), Val::Int(-4));
        assert_eq!(ev("2 ** 3 ** 2", &store), Val::Int(512));
        assert_eq!(ev("name + \"!\"", &store), Val::Str("boss!".into()));
        assert_eq!(ev("hello world", &store), Val::Str("hello world".into()));
        assert_eq!(ev("unset", &store), Val::Int(0));
        assert_eq!(ev("1 < count <= 4", &store), Val::Bool(true));
        assert_eq!(ev("count > 3 and not false", &store), Val::Bool(true));
        assert_eq!(ev("'a' if count > 9 else 'b'", &store), Val::Str("b".into()));
        assert_eq!(ev("max(1, count, 2)", &store), Val::Int(4));
        assert_eq!(ev("len(name)", &store), Val::Int(4));
        assert_eq!(ev("round(2.5)", &store), Val::Int(2));
        assert_eq!(ev("int('3') + float(1)", &store), Val::Float(4.0));
        let roll = ev("randint(1, 6)", &store);
        assert!(matches!(roll, Val::Int(1..=6)));
        assert!(evaluate("1 / 0", &store).is_err());
        assert!(evaluate("a[0]", &store).is_err());
        assert!(evaluate("open('x')", &store).is_err());
    }

    #[test]
    fn calc_compare_expand_assign() {
        let store = Store::default();
        assert_eq!(calculate(Val::Str("3".into()), "×", Val::Int(2)).unwrap(), Val::Int(6));
        assert_eq!(calculate(Val::Int(7), "÷", Val::Int(2)).unwrap(), Val::Float(3.5));
        assert_eq!(calculate(Val::Str("hp".into()), "+", Val::Int(1)).unwrap(), Val::Str("hp1".into()));
        assert!(compare(&Val::Str("5".into()), "==", &Val::Int(5)));
        assert!(compare(&Val::Str("abc".into()), ">", &Val::Int(5)) == ("abc" > "5"));
        store.set("slot", Val::Int(2));
        assert_eq!(expand("key {slot} {nope}", &store), "key 2 {nope}");
        let pairs = assignments("target = 3, label = \"x, y\", n = min(slot, 9)", &store).unwrap();
        assert_eq!(pairs[0], ("target".into(), Val::Int(3)));
        assert_eq!(pairs[1].1, Val::Str("x, y".into()));
        assert_eq!(pairs[2].1, Val::Int(2));
        assert!(assignments("3", &store).is_err());
        assert!(truthy(&Val::Str("off".into())) == false && truthy(&Val::Str("yes".into())));
        assert!(valid_name("hp_2") && !valid_name("2x") && !valid_name("max"));
    }
}
