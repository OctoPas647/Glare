//! Calculator. Understands what people actually type: `2x2`, `5 times 3`, `what is 12*4`, `√16`,
//! `3²`, `half of 80`, `20% off 50`, `80 + 15%`, `15% of 80`, `2^100` (exact), `1/3 + 1/6` (exact
//! fraction), `25!` (exact), `sin(30°)`, `0xff`, and equations: `2x+3=7`, `x^2=9`, `sin(x)=0.5`.
//!
//! Numbers are exact rationals (big integers / fractions) for + − × ÷ and whole powers, and fall
//! back to f64 for functions and irrational results. Everything here is pure and unit-tested.

use num_bigint::BigInt;
use num_integer::Integer;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::sync::Mutex;

static ANS: Mutex<Option<f64>> = Mutex::new(None);

/// Remember the last answer for `ans` (set by the UI when an answer is used).
pub fn set_ans(v: f64) {
    if let Ok(mut a) = ANS.lock() {
        *a = Some(v);
    }
}

fn ans() -> f64 {
    ANS.lock().ok().and_then(|a| *a).unwrap_or(0.0)
}

// ---------------------------------------------------------------- numbers

#[derive(Clone, Debug)]
pub enum Num {
    /// exact
    Q(BigRational),
    /// approximate
    F(f64),
}

fn q_int(i: i64) -> BigRational {
    BigRational::from_integer(BigInt::from(i))
}

fn q_to_f64(q: &BigRational) -> f64 {
    if let Some(f) = q.to_f64() {
        return f;
    }
    let (n, d) = (q.numer().to_f64().unwrap_or(f64::NAN), q.denom().to_f64().unwrap_or(f64::NAN));
    n / d
}

/// bits needed to hold a rational (numerator + denominator)
fn q_bits(q: &BigRational) -> u64 {
    q.numer().bits() + q.denom().bits()
}

const MAX_BITS: u64 = 120_000; // ~36 000 digits: plenty, and still instant

impl Num {
    pub fn f(&self) -> f64 {
        match self {
            Num::Q(q) => q_to_f64(q),
            Num::F(f) => *f,
        }
    }
    fn int(i: i64) -> Num {
        Num::Q(q_int(i))
    }
    fn exact(&self) -> Option<&BigRational> {
        match self {
            Num::Q(q) => Some(q),
            _ => None,
        }
    }
    fn add(&self, o: &Num) -> Num {
        match (self, o) {
            (Num::Q(a), Num::Q(b)) => Num::Q(a + b),
            _ => Num::F(self.f() + o.f()),
        }
    }
    fn sub(&self, o: &Num) -> Num {
        match (self, o) {
            (Num::Q(a), Num::Q(b)) => Num::Q(a - b),
            _ => Num::F(self.f() - o.f()),
        }
    }
    fn mul(&self, o: &Num) -> Num {
        match (self, o) {
            (Num::Q(a), Num::Q(b)) if q_bits(a) + q_bits(b) < MAX_BITS => Num::Q(a * b),
            _ => Num::F(self.f() * o.f()),
        }
    }
    fn div(&self, o: &Num) -> Num {
        match (self, o) {
            (Num::Q(a), Num::Q(b)) if !b.is_zero() => Num::Q(a / b),
            _ => Num::F(self.f() / o.f()),
        }
    }
    fn neg(&self) -> Num {
        match self {
            Num::Q(a) => Num::Q(-a),
            Num::F(f) => Num::F(-f),
        }
    }
    fn rem(&self, o: &Num) -> Num {
        match (self, o) {
            (Num::Q(a), Num::Q(b)) if !b.is_zero() => {
                // euclidean remainder on rationals: a - b*floor(a/b)
                let k = (a / b).floor();
                let r = a - b * k;
                Num::Q(if r.is_negative() { r + b.abs() } else { r })
            }
            _ => Num::F(self.f().rem_euclid(o.f())),
        }
    }
    fn pow(&self, e: &Num) -> Num {
        if let (Num::Q(b), Num::Q(ex)) = (self, e) {
            if ex.is_integer() {
                if let Some(n) = ex.to_integer().to_i64() {
                    if n.unsigned_abs() <= 100_000 && (q_bits(b).max(1)).saturating_mul(n.unsigned_abs()) <= MAX_BITS && !(b.is_zero() && n < 0) {
                        return Num::Q(b.pow(n as i32));
                    }
                }
            } else if let Some(d) = ex.denom().to_u32().filter(|d| *d <= 12) {
                // exact roots: 16^0.5, 27^(1/3), (-8)^(1/3)
                if let Some(r) = exact_root(b, d) {
                    return Num::Q(r).pow(&Num::Q(BigRational::from_integer(ex.numer().clone())));
                }
            }
        }
        let (b, x) = (self.f(), e.f());
        if b < 0.0 && x.fract() != 0.0 {
            // real odd roots of negatives: (-8)^(1/3) = -2
            let inv = 1.0 / x;
            if (inv.round() - inv).abs() < 1e-9 && (inv.round() as i64) % 2 != 0 {
                return Num::F(-(-b).powf(x));
            }
        }
        Num::F(b.powf(x))
    }
}

/// n-th root of a rational if it is exact.
fn exact_root(q: &BigRational, n: u32) -> Option<BigRational> {
    if n == 0 {
        return None;
    }
    let neg = q.is_negative();
    if neg && n % 2 == 0 {
        return None;
    }
    let num = q.numer().abs();
    let den = q.denom().clone();
    let rn = num.nth_root(n);
    let rd = den.nth_root(n);
    if num::pow(&rn, n) == num && num::pow(&rd, n) == den {
        let r = BigRational::new(rn, rd);
        Some(if neg { -r } else { r })
    } else {
        None
    }
}

mod num {
    use num_bigint::BigInt;
    pub fn pow(b: &BigInt, n: u32) -> BigInt {
        num_traits::pow(b.clone(), n as usize)
    }
}

// ---------------------------------------------------------------- tokens

#[derive(Clone, Debug)]
enum Tok {
    Num(Num),
    Ident(String),
    Op(char),
    LParen,
    RParen,
    Comma,
    Eq,
    End,
}

impl Tok {
    fn is(&self, c: char) -> bool {
        matches!(self, Tok::Op(o) if *o == c)
    }
}

const FUNCTIONS: &[&str] = &[
    "sqrt", "cbrt", "abs", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "ln", "log", "log2", "log10", "exp",
    "floor", "ceil", "round", "min", "max", "pow", "sign", "fact", "deg", "rad", "root", "avg", "sum", "gcd", "lcm", "cot", "sec", "csc",
];
const CONSTANTS: &[&str] = &["pi", "π", "e", "tau", "τ", "phi", "φ", "ans"];

fn is_known(name: &str) -> bool {
    FUNCTIONS.contains(&name) || CONSTANTS.contains(&name) || name == "mod" || name == "of"
}

/// "123", "1.5", "1e-3", "3,5" (decimal comma), "1,000" (thousands) -> exact rational
fn parse_decimal(int: &str, frac: &str, exp: i32) -> Option<BigRational> {
    let digits = format!("{int}{frac}");
    let n: BigInt = if digits.is_empty() { BigInt::zero() } else { digits.parse().ok()? };
    let mut q = BigRational::new(n, num::pow(&BigInt::from(10), frac.len() as u32));
    if exp != 0 {
        if exp.unsigned_abs() > 4000 {
            return None;
        }
        let p = BigRational::from_integer(num::pow(&BigInt::from(10), exp.unsigned_abs()));
        q = if exp > 0 { q * p } else { q / p };
    }
    Some(q)
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    let next_nonspace = |j: usize| -> Option<char> { c[j..].iter().copied().find(|ch| !ch.is_whitespace()) };
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 0x.. / 0b.. / 0o..
        if ch == '0' && i + 2 < c.len() + 1 && i + 1 < c.len() && matches!(c[i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O') {
            let radix = match c[i + 1] {
                'x' | 'X' => 16,
                'b' | 'B' => 2,
                _ => 8,
            };
            let mut j = i + 2;
            while j < c.len() && c[j].is_digit(radix) {
                j += 1;
            }
            if j > i + 2 && !(j < c.len() && c[j].is_alphanumeric()) {
                let digits: String = c[i + 2..j].iter().collect();
                out.push(Tok::Num(Num::Q(BigRational::from_integer(BigInt::parse_bytes(digits.as_bytes(), radix)?))));
                i = j;
                continue;
            }
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let mut int = String::new();
            let mut frac = String::new();
            let mut dot = false;
            let mut exp = 0i32;
            while i < c.len() {
                let d = c[i];
                if d.is_ascii_digit() {
                    if dot {
                        frac.push(d)
                    } else {
                        int.push(d)
                    }
                    i += 1;
                } else if d == '.' && !dot && i + 1 < c.len() && c[i + 1].is_ascii_digit() {
                    dot = true;
                    i += 1;
                } else if d == ',' && i + 1 < c.len() && c[i + 1].is_ascii_digit() {
                    let mut k = i + 1;
                    while k < c.len() && c[k].is_ascii_digit() {
                        k += 1;
                    }
                    if k - (i + 1) == 3 && !dot {
                        i += 1; // 1,000 thousands separator
                    } else if !dot {
                        dot = true; // 3,5 decimal comma
                        i += 1;
                    } else {
                        break;
                    }
                } else if (d == 'e' || d == 'E')
                    && i + 1 < c.len()
                    && (c[i + 1].is_ascii_digit() || ((c[i + 1] == '-' || c[i + 1] == '+') && i + 2 < c.len() && c[i + 2].is_ascii_digit()))
                {
                    i += 1;
                    let mut es = String::new();
                    if c[i] == '-' || c[i] == '+' {
                        es.push(c[i]);
                        i += 1;
                    }
                    while i < c.len() && c[i].is_ascii_digit() {
                        es.push(c[i]);
                        i += 1;
                    }
                    exp = es.parse().ok()?;
                    break;
                } else {
                    break;
                }
            }
            let mut q = parse_decimal(&int, &frac, exp)?;
            // 10k = 10 000
            if i < c.len() && (c[i] == 'k' || c[i] == 'K') && !(i + 1 < c.len() && c[i + 1].is_alphabetic()) {
                q *= q_int(1000);
                i += 1;
            }
            out.push(Tok::Num(Num::Q(q)));
            continue;
        }
        if ch.is_alphabetic() {
            let mut j = i;
            while j < c.len() && c[j].is_alphabetic() {
                j += 1;
            }
            let word: String = c[i..j].iter().collect::<String>().to_lowercase();
            // log2 / log10 keep their digits
            if word == "log" && j < c.len() && c[j].is_ascii_digit() {
                let mut k = j;
                while k < c.len() && c[k].is_ascii_digit() {
                    k += 1;
                }
                let full = format!("log{}", c[j..k].iter().collect::<String>());
                if full == "log2" || full == "log10" {
                    out.push(Tok::Ident(full));
                    i = k;
                    continue;
                }
            }
            // "2x2", "3 x 4", "(1+2)x3": x between two operands is multiplication
            if word == "x" {
                let prev_operand = matches!(out.last(), Some(Tok::Num(_)) | Some(Tok::RParen));
                let next = next_nonspace(j);
                if prev_operand && matches!(next, Some(n) if n.is_ascii_digit() || n == '(' || n == '.') {
                    out.push(Tok::Op('*'));
                    i = j;
                    continue;
                }
            }
            out.push(Tok::Ident(word));
            i = j;
            continue;
        }
        match ch {
            '(' | '[' => out.push(Tok::LParen),
            ')' | ']' => out.push(Tok::RParen),
            ',' | ';' => out.push(Tok::Comma),
            '=' => {
                if i + 1 < c.len() && c[i + 1] == '=' {
                    i += 1; // "==" same as "="
                }
                out.push(Tok::Eq)
            }
            '*' => {
                if i + 1 < c.len() && c[i + 1] == '*' {
                    out.push(Tok::Op('^'));
                    i += 1;
                } else {
                    out.push(Tok::Op('*'))
                }
            }
            '+' | '-' | '/' | '^' | '%' | '!' | '°' => out.push(Tok::Op(ch)),
            'π' => out.push(Tok::Ident("pi".into())),
            'τ' => out.push(Tok::Ident("tau".into())),
            'φ' => out.push(Tok::Ident("phi".into())),
            _ => return None,
        }
        i += 1;
    }
    out.push(Tok::End);
    Some(out)
}

// ---------------------------------------------------------------- parser

#[derive(Clone, Debug)]
struct Val {
    n: Num,
    pct: bool,
}

impl Val {
    fn n(n: Num) -> Val {
        Val { n, pct: false }
    }
    fn num(&self) -> Num {
        if self.pct {
            self.n.div(&Num::int(100))
        } else {
            self.n.clone()
        }
    }
}

struct Parser<'a> {
    t: &'a [Tok],
    p: usize,
    var: Option<(&'a str, Num)>,
    depth: u32,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Tok {
        &self.t[self.p.min(self.t.len() - 1)]
    }
    fn bump(&mut self) {
        if self.p < self.t.len() - 1 {
            self.p += 1;
        }
    }

    fn expr(&mut self) -> Option<Val> {
        self.depth += 1;
        if self.depth > 200 {
            return None;
        }
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Tok::Op(o @ ('+' | '-')) => *o,
                _ => break,
            };
            self.bump();
            let right = self.term()?;
            // 80 + 15% = 92
            let r = if right.pct { left.num().mul(&right.n).div(&Num::int(100)) } else { right.num() };
            left = Val::n(if op == '+' { left.num().add(&r) } else { left.num().sub(&r) });
        }
        self.depth -= 1;
        Some(left)
    }

    fn starts_implicit(&self) -> bool {
        match self.peek() {
            Tok::LParen => true,
            Tok::Ident(s) => s != "mod" && s != "of",
            _ => false,
        }
    }

    fn term(&mut self) -> Option<Val> {
        let mut left = self.unary()?;
        loop {
            match self.peek().clone() {
                Tok::Op(op @ ('*' | '/')) => {
                    self.bump();
                    let r = self.unary()?;
                    left = Val::n(if op == '*' { left.num().mul(&r.num()) } else { left.num().div(&r.num()) });
                }
                Tok::Ident(s) if s == "mod" => {
                    self.bump();
                    let r = self.unary()?;
                    left = Val::n(left.num().rem(&r.num()));
                }
                // implicit multiplication: 2pi, 3(4+1), 2x — but never "2 3"
                _ if self.starts_implicit() => {
                    let r = self.unary()?;
                    left = Val::n(left.num().mul(&r.num()));
                }
                _ => return Some(left),
            }
        }
    }

    fn unary(&mut self) -> Option<Val> {
        match self.peek() {
            Tok::Op('-') => {
                self.bump();
                let v = self.unary()?;
                Some(Val { n: v.n.neg(), pct: v.pct })
            }
            Tok::Op('+') => {
                self.bump();
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Option<Val> {
        let b = self.postfix()?;
        if self.peek().is('^') {
            self.bump();
            let e = self.unary()?;
            return Some(Val::n(b.num().pow(&e.num())));
        }
        Some(b)
    }

    fn postfix(&mut self) -> Option<Val> {
        let mut v = self.primary()?;
        loop {
            let op = match self.peek() {
                Tok::Op(o @ ('!' | '%' | '°')) => *o,
                _ => break,
            };
            self.bump();
            v = match op {
                '!' => Val::n(factorial(&v.num())?),
                '°' => Val::n(Num::F(v.num().f().to_radians())),
                _ => {
                    // "17 % 5" (modulo) vs "15%" (percent)
                    if matches!(self.peek(), Tok::Num(_)) {
                        let r = self.unary()?;
                        Val::n(v.num().rem(&r.num()))
                    } else {
                        Val { n: v.num(), pct: true }
                    }
                }
            };
        }
        Some(v)
    }

    fn primary(&mut self) -> Option<Val> {
        match self.peek().clone() {
            Tok::Num(n) => {
                self.bump();
                Some(Val::n(n))
            }
            Tok::LParen => {
                self.bump();
                let v = self.expr()?;
                if matches!(self.peek(), Tok::RParen) {
                    self.bump(); // a missing ')' is fine while typing
                }
                Some(v)
            }
            Tok::Ident(name) => {
                self.bump();
                if let Some((var, val)) = &self.var {
                    if *var == name {
                        return Some(Val::n(val.clone()));
                    }
                }
                let constant = match name.as_str() {
                    "pi" => Some(std::f64::consts::PI),
                    "e" => Some(std::f64::consts::E),
                    "tau" => Some(std::f64::consts::TAU),
                    "phi" => Some((1.0 + 5f64.sqrt()) / 2.0),
                    "ans" => Some(ans()),
                    _ => None,
                };
                if let Some(c) = constant {
                    return Some(Val::n(if name == "ans" { f_to_num(c) } else { Num::F(c) }));
                }
                if !FUNCTIONS.contains(&name.as_str()) {
                    return None;
                }
                let mut args = Vec::new();
                if matches!(self.peek(), Tok::LParen) {
                    self.bump();
                    if !matches!(self.peek(), Tok::RParen) {
                        args.push(self.expr()?.num());
                        while matches!(self.peek(), Tok::Comma) {
                            self.bump();
                            args.push(self.expr()?.num());
                        }
                    }
                    if matches!(self.peek(), Tok::RParen) {
                        self.bump();
                    }
                } else {
                    args.push(self.power()?.num()); // "sqrt 16", "sin 30°"
                }
                call(&name, &args).map(Val::n)
            }
            _ => None,
        }
    }
}

/// A float that is really a short decimal (e.g. a remembered answer) back to exact.
fn f_to_num(v: f64) -> Num {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9e15 {
        Num::int(v as i64)
    } else {
        Num::F(v)
    }
}

fn call(f: &str, a: &[Num]) -> Option<Num> {
    let x = a.first()?.clone();
    let y = a.get(1).cloned();
    let xf = x.f();
    let exact_int = |n: &Num| n.exact().filter(|q| q.is_integer()).map(|q| q.to_integer());
    Some(match f {
        "sqrt" => match x.exact().and_then(|q| exact_root(q, 2)) {
            Some(r) => Num::Q(r),
            None => Num::F(xf.sqrt()),
        },
        "cbrt" => match x.exact().and_then(|q| exact_root(q, 3)) {
            Some(r) => Num::Q(r),
            None => Num::F(xf.cbrt()),
        },
        "root" => {
            let n = y.as_ref().map(|n| n.f()).unwrap_or(2.0);
            match (x.exact(), (n.fract() == 0.0 && n > 0.0 && n <= 64.0).then_some(n as u32)) {
                (Some(q), Some(k)) => match exact_root(q, k) {
                    Some(r) => Num::Q(r),
                    None => x.pow(&Num::F(1.0 / n)),
                },
                _ => x.pow(&Num::F(1.0 / n)),
            }
        }
        "abs" => match &x {
            Num::Q(q) => Num::Q(q.abs()),
            Num::F(v) => Num::F(v.abs()),
        },
        "sin" => Num::F(xf.sin()),
        "cos" => Num::F(xf.cos()),
        "tan" => Num::F(xf.tan()),
        "cot" => Num::F(1.0 / xf.tan()),
        "sec" => Num::F(1.0 / xf.cos()),
        "csc" => Num::F(1.0 / xf.sin()),
        "asin" => Num::F(xf.asin()),
        "acos" => Num::F(xf.acos()),
        "atan" => Num::F(y.map(|y| xf.atan2(y.f())).unwrap_or(xf.atan())),
        "sinh" => Num::F(xf.sinh()),
        "cosh" => Num::F(xf.cosh()),
        "tanh" => Num::F(xf.tanh()),
        "ln" => Num::F(xf.ln()),
        "log" => Num::F(y.map(|b| xf.log(b.f())).unwrap_or(xf.log10())),
        "log2" => Num::F(xf.log2()),
        "log10" => Num::F(xf.log10()),
        "exp" => Num::F(xf.exp()),
        "floor" => match &x {
            Num::Q(q) => Num::Q(q.floor()),
            Num::F(v) => Num::F(v.floor()),
        },
        "ceil" => match &x {
            Num::Q(q) => Num::Q(q.ceil()),
            Num::F(v) => Num::F(v.ceil()),
        },
        "round" => match (&x, y) {
            (Num::Q(q), None) => Num::Q(q.round()),
            (_, Some(d)) => {
                let m = 10f64.powi(d.f() as i32);
                Num::F((xf * m).round() / m)
            }
            (Num::F(v), None) => Num::F(v.round()),
        },
        "min" => a.iter().cloned().reduce(|m, v| if v.f() < m.f() { v } else { m })?,
        "max" => a.iter().cloned().reduce(|m, v| if v.f() > m.f() { v } else { m })?,
        "sum" => a.iter().skip(1).fold(x.clone(), |s, v| s.add(v)),
        "avg" => a.iter().skip(1).fold(x.clone(), |s, v| s.add(v)).div(&Num::int(a.len() as i64)),
        "gcd" | "lcm" => {
            let mut acc = exact_int(&x)?;
            for v in &a[1..] {
                let b = exact_int(v)?;
                acc = if f == "gcd" { acc.gcd(&b) } else { acc.lcm(&b) };
            }
            Num::Q(BigRational::from_integer(acc))
        }
        "pow" => x.pow(&y.unwrap_or(Num::int(2))),
        "sign" => Num::int(if xf > 0.0 { 1 } else if xf < 0.0 { -1 } else { 0 }),
        "fact" => factorial(&x)?,
        "deg" => Num::F(xf.to_degrees()),
        "rad" => Num::F(xf.to_radians()),
        _ => return None,
    })
}

fn factorial(n: &Num) -> Option<Num> {
    if let Some(q) = n.exact() {
        if q.is_integer() && !q.is_negative() {
            let k = q.to_integer().to_u64()?;
            if k <= 3000 {
                let mut acc = BigInt::one();
                for i in 2..=k {
                    acc *= i;
                }
                return Some(Num::Q(BigRational::from_integer(acc)));
            }
            return Some(Num::F(f64::INFINITY));
        }
    }
    let x = n.f();
    if x < 0.0 && x.fract() == 0.0 {
        return None;
    }
    Some(Num::F(gamma(x + 1.0)))
}

fn gamma(x: f64) -> f64 {
    if x < 0.5 {
        return std::f64::consts::PI / ((std::f64::consts::PI * x).sin() * gamma(1.0 - x));
    }
    let g = [
        0.999_999_999_999_809_9, 676.520_368_121_885_1, -1_259.139_216_722_402_8, 771.323_428_777_653_1, -176.615_029_162_140_6,
        12.507_343_278_686_905, -0.138_571_095_265_720_12, 9.984_369_578_019_572e-6, 1.505_632_735_149_311_6e-7,
    ];
    let x = x - 1.0;
    let t = x + 7.5;
    let mut a = g[0];
    for (i, gi) in g.iter().enumerate().skip(1) {
        a += gi / (x + i as f64);
    }
    (2.0 * std::f64::consts::PI).sqrt() * t.powf(x + 0.5) * (-t).exp() * a
}

/// Evaluate a token slice (ending in End) with an optional variable binding.
fn eval_toks(t: &[Tok], var: Option<(&str, Num)>) -> Option<Num> {
    let mut p = Parser { t, p: 0, var, depth: 0 };
    let v = p.expr()?;
    if !matches!(p.peek(), Tok::End) {
        return None;
    }
    let n = v.num();
    match &n {
        Num::F(f) if !f.is_finite() => None,
        // numerical noise from trig: sin(pi) = 1.2e-16 -> 0
        Num::F(f) if f.abs() < 1e-13 => Some(Num::int(0)),
        _ => Some(n),
    }
}

// ---------------------------------------------------------------- natural language

fn replace_words(s: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = format!(" {s} ");
    for (a, b) in pairs {
        out = out.replace(a, b);
    }
    out.trim().to_string()
}

/// Turn what people type into an expression. Returns (expression, display suffix such as "%").
pub fn normalize(input: &str) -> (String, &'static str) {
    let mut s = input.trim().to_lowercase();
    // unicode math
    let mut u = String::with_capacity(s.len() + 8);
    let mut in_sup = false;
    for ch in s.chars() {
        let sup = match ch {
            '⁰' => Some('0'),
            '¹' => Some('1'),
            '²' => Some('2'),
            '³' => Some('3'),
            '⁴' => Some('4'),
            '⁵' => Some('5'),
            '⁶' => Some('6'),
            '⁷' => Some('7'),
            '⁸' => Some('8'),
            '⁹' => Some('9'),
            '⁻' => Some('-'),
            _ => None,
        };
        if let Some(d) = sup {
            if !in_sup {
                u.push('^');
                in_sup = true;
            }
            u.push(d);
            continue;
        }
        in_sup = false;
        match ch {
            '×' | '·' | '∙' | '⋅' => u.push('*'),
            '÷' | '∕' => u.push('/'),
            '−' | '–' | '—' => u.push('-'),
            '√' => u.push_str(" sqrt "),
            '∛' => u.push_str(" cbrt "),
            '½' => u.push_str("(1/2)"),
            '¼' => u.push_str("(1/4)"),
            '¾' => u.push_str("(3/4)"),
            '⅓' => u.push_str("(1/3)"),
            '⅔' => u.push_str("(2/3)"),
            '?' => {}
            c => u.push(c),
        }
    }
    s = u.trim().to_string();
    for p in [
        "what is ", "what's ", "whats ", "how much is ", "calculate ", "compute ", "evaluate ", "solve ", "calc ", "колко е ", "колко прави ",
        "изчисли ", "пресметни ", "реши ",
    ] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.trim().to_string();
        }
    }
    // a lone trailing "=" means "give me the answer"
    if s.ends_with('=') && s.matches('=').count() == 1 {
        s = s.trim_end_matches('=').trim().to_string();
    }
    // "25 is what percent of 200", "what percent of 200 is 25"
    if let Some(i) = s.find(" is what percent of ").or_else(|| s.find(" is what % of ")) {
        let pat = if s.contains(" is what percent of ") { " is what percent of " } else { " is what % of " };
        let (a, b) = (&s[..i], &s[i + pat.len()..]);
        return (format!("({a}) / ({b}) * 100"), "%");
    }
    if let Some(r) = s.strip_prefix("what percent of ").or_else(|| s.strip_prefix("what % of ")) {
        if let Some((b, a)) = r.split_once(" is ") {
            return (format!("({a}) / ({b}) * 100"), "%");
        }
    }
    s = replace_words(
        &s,
        &[
            (" multiplied by ", " * "),
            (" times ", " * "),
            (" divided by ", " / "),
            (" over ", " / "),
            (" plus ", " + "),
            (" minus ", " - "),
            (" modulo ", " mod "),
            (" to the power of ", " ^ "),
            (" raised to ", " ^ "),
            (" squared ", " ^ 2 "),
            (" cubed ", " ^ 3 "),
            (" square root of ", " sqrt "),
            (" cube root of ", " cbrt "),
            (" sqrt of ", " sqrt "),
            (" root of ", " sqrt "),
            (" half of ", " (1/2) * "),
            (" a third of ", " (1/3) * "),
            (" third of ", " (1/3) * "),
            (" a quarter of ", " (1/4) * "),
            (" quarter of ", " (1/4) * "),
            (" double ", " 2 * "),
            (" twice ", " 2 * "),
            (" triple ", " 3 * "),
            (" per cent", "%"),
            (" percent", "%"),
            (" thousand ", " * 1000 "),
            (" million ", " * 1000000 "),
            (" billion ", " * 1000000000 "),
            (" плюс ", " + "),
            (" минус ", " - "),
            (" по ", " * "),
            (" умножено на ", " * "),
            (" делено на ", " / "),
            (" на квадрат ", " ^ 2 "),
            (" на куб ", " ^ 3 "),
            (" на степен ", " ^ "),
            (" корен квадратен от ", " sqrt "),
            (" корен от ", " sqrt "),
            (" процента", "%"),
            (" процент", "%"),
        ],
    );
    // percentages in words
    for (pat, sign) in [("% off ", "-"), ("% discount on ", "-"), ("% less than ", "-"), ("% more than ", "+"), ("% on top of ", "+"), ("% отстъпка от ", "-")] {
        if let Some(i) = s.find(pat) {
            let (a, b) = (s[..i].trim(), s[i + pat.len()..].trim());
            if !a.is_empty() && !b.is_empty() {
                return (format!("({b}) {sign} ({a})%"), "");
            }
        }
    }
    (s, "")
}

// ---------------------------------------------------------------- formatting

fn group_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{202F}'); // narrow no-break space
        }
        out.push(ch);
    }
    out
}

fn fmt_bigint(n: &BigInt) -> String {
    let s = n.abs().to_string();
    let sign = if n.is_negative() { "-" } else { "" };
    if s.len() <= 120 {
        return format!("{sign}{}", group_digits(&s));
    }
    // too long to show: scientific, the copy still has every digit
    let mant = format!("{}.{}", &s[..1], &s[1..10]);
    format!("{sign}{mant}×10{}", superscript(&(s.len() - 1).to_string()))
}

fn superscript(e: &str) -> String {
    e.chars()
        .map(|c| match c {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            '-' => '⁻',
            c => c,
        })
        .collect()
}

/// Decimal expansion of a rational if it terminates within `max` places.
fn terminating(q: &BigRational, max: usize) -> Option<String> {
    let mut d = q.denom().clone();
    let (two, five) = (BigInt::from(2), BigInt::from(5));
    let mut places = 0usize;
    let (mut twos, mut fives) = (0usize, 0usize);
    while (&d % &two).is_zero() {
        d /= &two;
        twos += 1;
    }
    while (&d % &five).is_zero() {
        d /= &five;
        fives += 1;
    }
    if !d.is_one() {
        return None;
    }
    places = places.max(twos).max(fives);
    if places > max {
        return None;
    }
    let scaled = q * BigRational::from_integer(num::pow(&BigInt::from(10), places as u32));
    let n = scaled.to_integer();
    let neg = n.is_negative();
    let s = n.abs().to_string();
    let s = format!("{:0>width$}", s, width = places + 1);
    let (int, frac) = s.split_at(s.len() - places);
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&group_digits(int));
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    Some(out)
}

fn plain_q(q: &BigRational) -> String {
    if q.is_integer() {
        return q.to_integer().to_string();
    }
    terminating(q, 40).map(|s| s.replace('\u{202F}', "")).unwrap_or_else(|| plain(q_to_f64(q)))
}

/// (shown, fraction-or-detail, copy)
fn show(n: &Num) -> (String, Option<String>, String) {
    match n {
        Num::Q(q) if q.is_integer() => {
            let i = q.to_integer();
            let digits = i.abs().to_string().len();
            let detail = (digits > 120).then(|| format!("{digits} digits"));
            (fmt_bigint(&i), detail, i.to_string())
        }
        Num::Q(q) => {
            let f = q_to_f64(q).abs();
            if f < 1e-7 || f >= 1e15 {
                return (format(q_to_f64(q)), None, plain(q_to_f64(q)));
            }
            if let Some(t) = terminating(q, 20) {
                return (t, None, plain_q(q));
            }
            let frac = (q.denom().bits() <= 40 && q.numer().bits() <= 60).then(|| format!("{}/{}", q.numer(), q.denom()));
            (format(q_to_f64(q)), frac, plain(q_to_f64(q)))
        }
        Num::F(f) => (format(*f), None, plain(*f)),
    }
}

/// Human formatting of a float: grouping, up to 10 decimals, scientific for huge/tiny numbers.
pub fn format(v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() { "NaN".into() } else if v > 0.0 { "∞".into() } else { "-∞".into() };
    }
    let av = v.abs();
    if av != 0.0 && (av >= 1e15 || av < 1e-7) {
        let s = format!("{v:.8e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}×10{}", superscript(e));
    }
    let r = (v * 1e10).round() / 1e10;
    let s = format!("{r:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let (neg, digits) = if let Some(d) = int.strip_prefix('-') { (true, d) } else { (false, int) };
    let mut out = String::new();
    if neg && (digits != "0" || frac.is_some()) {
        out.push('-');
    }
    out.push_str(&group_digits(digits));
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

/// Plain machine-readable form for copying.
pub fn plain(v: f64) -> String {
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-9) {
        return format!("{v:e}");
    }
    let r = (v * 1e12).round() / 1e12;
    let s = format!("{r:.12}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// "2*2" -> "2 × 2" for the subtitle.
fn pretty(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len() + 8);
    let chars: Vec<char> = expr.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '*' => out.push_str(" × "),
            '/' => out.push_str(" ÷ "),
            '+' => out.push_str(" + "),
            '-' => {
                // binary minus gets spaces, a sign doesn't
                let prev = chars[..i].iter().rev().find(|c| !c.is_whitespace());
                let sci = i >= 2 && matches!(chars[i - 1], 'e' | 'E') && chars[i - 2].is_ascii_digit();
                if sci {
                    out.push('-');
                } else if matches!(prev, Some(p) if p.is_alphanumeric() || *p == ')' || *p == '%' || *p == '!') {
                    out.push_str(" − ");
                } else {
                    out.push('−');
                }
            }
            '=' => out.push_str(" = "),
            ' ' => {}
            'x' if i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit() => out.push_str(" × "),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").replace("sqrt ", "√").replace("pi", "π")
}

// ---------------------------------------------------------------- public API

/// One calculator answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Calc {
    /// The big answer: "4", "x = 2", "1/2", "True"
    pub title: String,
    /// Extra form: the fraction "1/3", "±√2", "31 digits"
    pub detail: Option<String>,
    /// What was understood, pretty: "2 × 2"
    pub expr: String,
    /// Plain value for the clipboard
    pub copy: String,
    /// ASCII expression for Windows Calculator / Desmos
    pub input: String,
    pub equation: bool,
    /// Numeric value for `ans`
    pub value: Option<f64>,
}

/// Is this query a calculation (cheap check before evaluating)?
pub fn looks_like_math(s: &str) -> bool {
    calculate(s).is_some()
}

/// Just the number (used by unit/base conversions).
pub fn eval(input: &str) -> Option<f64> {
    let (expr, _) = normalize(input);
    let lower = expr.to_lowercase();
    if let Some(i) = lower.find("% of ") {
        let (a, b) = (eval(&expr[..i])?, eval(&expr[i + 5..])?);
        let v = a / 100.0 * b;
        return v.is_finite().then_some(v);
    }
    let t = tokenize(&expr)?;
    if t.iter().any(|x| matches!(x, Tok::Eq)) {
        return None;
    }
    eval_toks(&t, None).map(|n| n.f())
}

fn has_operation(t: &[Tok]) -> bool {
    t.iter().any(|x| match x {
        Tok::Op(_) | Tok::Eq => true,
        Tok::Ident(s) => FUNCTIONS.contains(&s.as_str()) || s == "mod",
        _ => false,
    }) || t.windows(2).any(|w| matches!((&w[0], &w[1]), (Tok::Num(_), Tok::Ident(_)) | (Tok::Num(_), Tok::LParen) | (Tok::RParen, Tok::LParen)))
}

/// Single-letter names that aren't constants or functions.
fn unknowns(t: &[Tok]) -> Option<Vec<String>> {
    let mut v: Vec<String> = Vec::new();
    for x in t {
        if let Tok::Ident(s) = x {
            if is_known(s) {
                continue;
            }
            if s.chars().count() != 1 {
                return None; // a word we don't understand: not math (e.g. "7zip", "office")
            }
            if !v.contains(s) {
                v.push(s.clone());
            }
        }
    }
    Some(v)
}

/// The whole calculator: natural input, exact numbers, percentages, equations.
pub fn calculate(input: &str) -> Option<Calc> {
    let raw = input.trim();
    if raw.chars().count() < 2 && !raw.chars().all(|c| c == 'π') {
        return None;
    }
    let (expr, suffix) = normalize(raw);
    if expr.is_empty() {
        return None;
    }
    // "15% of 80"
    if let Some(i) = expr.find("% of ") {
        let (a, b) = (&expr[..i], &expr[i + 5..]);
        let (ta, tb) = (tokenize(a)?, tokenize(b)?);
        let (va, vb) = (eval_toks(&ta, None)?, eval_toks(&tb, None)?);
        let v = va.mul(&vb).div(&Num::int(100));
        let (title, detail, copy) = show(&v);
        return Some(Calc {
            title,
            detail,
            expr: format!("{}% of {}", pretty(a), pretty(b)),
            copy,
            input: format!("{a}/100*({b})"),
            equation: false,
            value: Some(v.f()),
        });
    }
    let toks = tokenize(&expr)?;
    let vars = unknowns(&toks)?;
    let eqs = toks.iter().filter(|x| matches!(x, Tok::Eq)).count();
    if eqs > 1 {
        return None;
    }
    if eqs == 1 {
        return solve(&expr, &toks, &vars);
    }
    if !vars.is_empty() {
        return None;
    }
    if toks.len() == 3 && matches!(toks[0], Tok::Op('-' | '+')) && matches!(toks[1], Tok::Num(_)) {
        return None; // "-5" is just a number
    }
    let only_constant = toks.len() == 2 && matches!(&toks[0], Tok::Ident(s) if s == "pi" || s == "tau" || s == "phi");
    if !has_operation(&toks) && !only_constant {
        return None; // a plain number isn't a calculation
    }
    let v = eval_toks(&toks, None)?;
    let (mut title, detail, copy) = show(&v);
    title.push_str(suffix);
    Some(Calc { title, detail, expr: pretty(&expr), copy, input: expr.replace(' ', ""), equation: false, value: Some(v.f()) })
}

// ---------------------------------------------------------------- equations

fn split_eq(t: &[Tok]) -> (Vec<Tok>, Vec<Tok>) {
    let i = t.iter().position(|x| matches!(x, Tok::Eq)).unwrap_or(t.len());
    let mut l: Vec<Tok> = t[..i].to_vec();
    l.push(Tok::End);
    let mut r: Vec<Tok> = t[(i + 1).min(t.len())..].to_vec();
    if !matches!(r.last(), Some(Tok::End)) {
        r.push(Tok::End);
    }
    (l, r)
}

fn solve(expr: &str, t: &[Tok], vars: &[String]) -> Option<Calc> {
    let (l, r) = split_eq(t);
    if l.len() <= 1 || r.len() <= 1 {
        return None;
    }
    let shown = pretty(expr);
    // no unknown: is it true?
    if vars.is_empty() {
        let (a, b) = (eval_toks(&l, None)?, eval_toks(&r, None)?);
        let equal = match (a.exact(), b.exact()) {
            (Some(x), Some(y)) => x == y,
            _ => (a.f() - b.f()).abs() <= 1e-9 * a.f().abs().max(b.f().abs()).max(1.0),
        };
        return Some(Calc {
            title: if equal { "True".into() } else { "False".into() },
            detail: (!equal).then(|| format!("{} ≠ {}", show(&a).0, show(&b).0)),
            expr: shown,
            copy: equal.to_string(),
            input: expr.replace(' ', ""),
            equation: true,
            value: None,
        });
    }
    if vars.len() != 1 {
        return None;
    }
    let x = vars[0].as_str();
    let g = |v: Num| -> Option<Num> { Some(eval_toks(&l, Some((x, v.clone())))?.sub(&eval_toks(&r, Some((x, v)))?)) };

    let done = |title: String, detail: Option<String>, copy: String, value: Option<f64>| {
        Some(Calc { title, detail, expr: shown.clone(), copy, input: expr.replace(' ', ""), equation: true, value })
    };

    // exact polynomial of degree <= 2? sample at 1..5
    let samples: Option<Vec<BigRational>> = (1..=5).map(|k| g(Num::int(k)).and_then(|n| n.exact().cloned())).collect();
    if let Some(s) = samples {
        let two = q_int(2);
        let a = (&s[2] - &s[1] * &two + &s[0]) / &two;
        let b = &s[1] - &s[0] - &a * q_int(3);
        let c = &s[0] - &a - &b;
        let fits = (4..=5).all(|k| {
            let kq = q_int(k);
            &a * &kq * &kq + &b * &kq + &c == s[(k - 1) as usize]
        });
        if fits {
            return solve_quadratic(x, &a, &b, &c, done);
        }
    }

    // numeric: sign changes over a wide range, refined by bisection
    let gf = |v: f64| g(Num::F(v)).map(|n| n.f()).filter(|f| f.is_finite());
    let mut roots: Vec<f64> = Vec::new();
    let n = 2500;
    for side in [1.0f64, -1.0] {
        // dense near 0, reaching ±1010; walk outwards so the roots nearest zero come first
        let xs = (0..=n).map(|i| {
            let t = i as f64 / n as f64;
            side * (t * t * t * 1000.0 + t * 10.0)
        });
        let mut prev: Option<(f64, f64)> = None;
        let mut found = 0;
        for xv in xs {
            let Some(y) = gf(xv) else {
                prev = None;
                continue;
            };
            if y == 0.0 {
                roots.push(xv);
                found += 1;
            } else if let Some((px, py)) = prev {
                if py.signum() != y.signum() && py != 0.0 {
                    let (mut lo, mut hi, mut ylo) = (px, xv, py);
                    for _ in 0..90 {
                        let mid = 0.5 * (lo + hi);
                        let Some(ym) = gf(mid) else { break };
                        if ym.signum() == ylo.signum() {
                            lo = mid;
                            ylo = ym;
                        } else {
                            hi = mid;
                        }
                    }
                    let root = 0.5 * (lo + hi);
                    // skip poles (tan, 1/x): the value must really be ~0 there
                    if gf(root).map(|v| v.abs() < 1e-6 * (1.0 + root.abs())).unwrap_or(false) {
                        roots.push(root);
                        found += 1;
                    }
                }
            }
            prev = Some((xv, y));
            if found >= 40 {
                break;
            }
        }
    }
    roots.sort_by(|a, b| a.abs().total_cmp(&b.abs()).then(b.total_cmp(a)));
    roots.dedup_by(|a, b| (*a - *b).abs() < 1e-7 * (1.0 + a.abs()));
    if roots.is_empty() {
        return done("No real solution".into(), None, String::new(), None);
    }
    let many = roots.len() > 3;
    let list: Vec<String> = roots.iter().take(3).map(|r| format(clean(*r))).collect();
    let title = format!("{x} ≈ {}{}", list.join(", "), if many { ", …" } else { "" });
    let copy = list.join(", ").replace('\u{202F}', "");
    let detail = many.then(|| if roots.len() >= 40 { "repeats — showing the solutions nearest 0".to_string() } else { format!("{} solutions between −1000 and 1000", roots.len()) });
    done(title, detail, copy, Some(roots[0]))
}

/// round away float noise like 0.49999999999 -> 0.5
fn clean(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if (r - v).abs() < 1e-9 {
        r
    } else {
        v
    }
}

/// Largest square factor: 8 -> (2, 2) so √8 = 2√2.
fn simplify_sqrt(n: &BigInt) -> Option<(BigInt, BigInt)> {
    let mut rest = n.clone();
    let mut outside = BigInt::one();
    if rest.bits() > 64 {
        return None;
    }
    let mut f = BigInt::from(2);
    while &f * &f <= rest && f < BigInt::from(1_000_000) {
        let sq = &f * &f;
        while (&rest % &sq).is_zero() {
            rest /= &sq;
            outside *= &f;
        }
        f += 1;
    }
    Some((outside, rest))
}

fn sqrt_form(q: &BigRational) -> Option<String> {
    // √(p/q) = √(p·q)/q
    let pq = q.numer() * q.denom();
    let (out, inside) = simplify_sqrt(&pq)?;
    let coef = BigRational::new(out, q.denom().clone());
    let c = if coef.is_one() { String::new() } else if coef.is_integer() { coef.to_integer().to_string() } else { format!("({coef})") };
    Some(format!("{c}√{inside}"))
}

fn solve_quadratic(
    x: &str,
    a: &BigRational,
    b: &BigRational,
    c: &BigRational,
    done: impl Fn(String, Option<String>, String, Option<f64>) -> Option<Calc>,
) -> Option<Calc> {
    if a.is_zero() {
        if b.is_zero() {
            return if c.is_zero() {
                done(format!("True for every {x}"), None, "true".into(), None)
            } else {
                done("No solution".into(), None, String::new(), None)
            };
        }
        let r = Num::Q(-c / b);
        let (t, d, copy) = show(&r);
        return done(format!("{x} = {t}"), d, copy, Some(r.f()));
    }
    let two_a = a * q_int(2);
    let disc = b * b - a * c * q_int(4);
    let center = -b / &two_a;
    if disc.is_zero() {
        let (t, d, copy) = show(&Num::Q(center.clone()));
        return done(format!("{x} = {t}"), d, copy, Some(q_to_f64(&center)));
    }
    if disc.is_negative() {
        let im = (q_to_f64(&-disc.clone())).sqrt() / q_to_f64(&two_a).abs();
        let re = q_to_f64(&center);
        let title = if re == 0.0 { format!("{x} = ±{}i", format(im)) } else { format!("{x} = {} ± {}i", format(re), format(im)) };
        return done(title, Some("no real solution".into()), String::new(), None);
    }
    if let Some(root) = exact_root(&disc, 2) {
        let r1 = Num::Q(&center + &root / &two_a);
        let r2 = Num::Q(&center - &root / &two_a);
        let (mut lo, mut hi) = (r2, r1);
        if lo.f() > hi.f() {
            std::mem::swap(&mut lo, &mut hi);
        }
        if center.is_zero() {
            let (t, d, copy) = show(&hi);
            return done(format!("{x} = ±{t}"), d.map(|d| format!("±{d}")), copy, Some(hi.f()));
        }
        let (t1, _, c1) = show(&lo);
        let (t2, _, c2) = show(&hi);
        return done(format!("{x} = {t1} or {t2}"), None, format!("{c1}, {c2}"), Some(lo.f()));
    }
    // irrational roots: decimals + the exact √ form
    let half = BigRational::new(BigInt::one(), BigInt::from(4)) * &disc / (a * a); // (√disc / 2a)^2
    let off = q_to_f64(&half).sqrt();
    let cf = q_to_f64(&center);
    let form = sqrt_form(&half);
    if center.is_zero() {
        return done(format!("{x} = ±{}", format(off)), form.map(|f| format!("±{f}")), plain(off), Some(off));
    }
    let (r1, r2) = (cf - off, cf + off);
    let detail = form.map(|f| format!("{} ± {f}", show(&Num::Q(center.clone())).0));
    done(format!("{x} = {} or {}", format(r1), format(r2)), detail, format!("{}, {}", plain(r1), plain(r2)), Some(r1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(s: &str) -> f64 {
        eval(s).unwrap_or(f64::NAN)
    }
    fn t(s: &str) -> String {
        calculate(s).map(|c| c.title).unwrap_or_else(|| "-".into())
    }

    #[test]
    fn arithmetic() {
        assert_eq!(e("2+2*3"), 8.0);
        assert_eq!(e("(2+2)*3"), 12.0);
        assert_eq!(e("2^3^2"), 512.0);
        assert_eq!(e("2**10"), 1024.0);
        assert_eq!(e("-3^2"), -9.0);
        assert!((e("2pi") - 6.283185307).abs() < 1e-6);
        assert_eq!(e("3(4+1)"), 15.0);
        assert_eq!(e("80 + 15%"), 92.0);
        assert_eq!(e("15% of 80"), 12.0);
        assert_eq!(e("17 % 5"), 2.0);
        assert_eq!(e("5!"), 120.0);
        assert_eq!(e("sqrt(16)+1"), 5.0);
        assert_eq!(e("0xff"), 255.0);
        assert_eq!(e("1,000*2"), 2000.0);
        assert_eq!(e("3,5*2"), 7.0);
        assert_eq!(e("max(1, 9, 4)"), 9.0);
        assert!((e("sin(90°)") - 1.0).abs() < 1e-12);
        assert_eq!(e("10 mod 3"), 1.0);
        assert!(eval("hello").is_none());
        assert_eq!(format(1234567.5), "1\u{202F}234\u{202F}567.5");
        assert_eq!(plain(0.1 + 0.2), "0.3");
    }

    #[test]
    fn natural_input() {
        assert_eq!(t("2x2"), "4");
        assert_eq!(t("2 x 3"), "6");
        assert_eq!(t("2X2"), "4");
        assert_eq!(t("1920x1080"), "2\u{202F}073\u{202F}600");
        assert_eq!(t("5 times 3"), "15");
        assert_eq!(t("what is 12*4"), "48");
        assert_eq!(t("what's 7 plus 8?"), "15");
        assert_eq!(t("√16"), "4");
        assert_eq!(t("√2"), "1.4142135624");
        assert_eq!(t("3²"), "9");
        assert_eq!(t("2¹⁰"), "1\u{202F}024");
        assert_eq!(t("half of 80"), "40");
        assert_eq!(t("20% off 50"), "40");
        assert_eq!(t("10% more than 200"), "220");
        assert_eq!(t("25 is what percent of 200"), "12.5%");
        assert_eq!(t("12 squared"), "144");
        assert_eq!(t("square root of 81"), "9");
        assert_eq!(t("10 divided by 4"), "2.5");
        assert_eq!(t("2+2="), "4");
        assert_eq!(t("10k / 4"), "2\u{202F}500");
        assert_eq!(t("2 по 3"), "6");
        assert_eq!(t("6 ÷ 3 × 2"), "4");
        assert_eq!(t("sin(pi)"), "0");
        assert_eq!(t("pi"), "3.1415926536");
    }

    #[test]
    fn not_math() {
        for q in ["42", "-5", "chrome", "7zip", "office 365", "windows 11", "1.2.3", "25.12.2026", "c++", "3d builder", "2 3", "x", "18:30"] {
            assert!(calculate(q).is_none(), "{q} should not be math, got {:?}", calculate(q));
        }
    }

    #[test]
    fn exact() {
        assert_eq!(calculate("2^100").unwrap().copy, "1267650600228229401496703205376");
        assert_eq!(calculate("25!").unwrap().copy, "15511210043330985984000000");
        let c = calculate("1/3 + 1/6").unwrap();
        assert_eq!(c.title, "0.5");
        let c = calculate("1/3").unwrap();
        assert_eq!(c.detail.as_deref(), Some("1/3"));
        assert_eq!(calculate("0.1 + 0.2").unwrap().title, "0.3");
        assert_eq!(calculate("2/3 * 3").unwrap().title, "2");
        assert_eq!(calculate("27^(1/3)").unwrap().title, "3");
        assert_eq!(calculate("(-8)^(1/3)").unwrap().title, "-2");
        assert_eq!(calculate("gcd(12, 18)").unwrap().title, "6");
        assert!(calculate("1000!").unwrap().detail.unwrap().contains("2568 digits"));
    }

    #[test]
    fn equations() {
        assert_eq!(t("2x+3=7"), "x = 2");
        assert_eq!(t("x^2=9"), "x = ±3");
        assert_eq!(t("x^2 - 3x + 2 = 0"), "x = 1 or 2");
        assert_eq!(t("x/4 = 3"), "x = 12");
        assert_eq!(t("3y - 1 = 2y + 4"), "y = 5");
        assert_eq!(t("x^2 = 2"), "x = ±1.4142135624");
        assert_eq!(calculate("x^2 = 8").unwrap().detail.as_deref(), Some("±2√2"));
        assert_eq!(t("x^2 = -4"), "x = ±2i");
        assert_eq!(t("2x2=4"), "True");
        assert_eq!(t("2+2=5"), "False");
        assert_eq!(t("solve 5x = 1"), "x = 0.2");
        assert!(t("sin(x) = 0.5").starts_with("x ≈ "));
        assert!(t("x^3 = 27").contains('3'));
        assert_eq!(t("x + 1 = x + 2"), "No solution");
        assert_eq!(t("2(x+1) = 2x + 2"), "True for every x");
    }
}
