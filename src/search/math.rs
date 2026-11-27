//! Calculator: + - * / ^ ** % ! mod, parentheses, implicit multiplication (2pi, 3(4+1)),
//! functions, constants, hex/binary literals, percentages ("80 + 15%", "15% of 80"), degrees.

use std::cell::Cell;

thread_local! { static ANS: Cell<f64> = const { Cell::new(0.0) }; }

pub fn set_ans(v: f64) {
    ANS.with(|a| a.set(v));
}

#[derive(Clone, Copy, Debug)]
struct Val {
    v: f64,
    pct: bool,
}
impl Val {
    fn n(v: f64) -> Self {
        Val { v, pct: false }
    }
    fn num(self) -> f64 {
        if self.pct {
            self.v / 100.0
        } else {
            self.v
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
    Comma,
    End,
}

const FUNCTIONS: &[&str] = &[
    "sqrt", "cbrt", "abs", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "ln", "log", "log2",
    "log10", "exp", "floor", "ceil", "round", "min", "max", "pow", "sign", "fact", "deg", "rad", "root", "avg", "sum",
];

pub fn looks_like_math(s: &str) -> bool {
    let s = s.trim();
    if s.chars().count() < 2 {
        return false;
    }
    let has_digit = s.chars().any(|c| c.is_ascii_digit());
    let lower = s.to_lowercase();
    if !has_digit && !lower.contains("pi") && !s.contains('π') {
        return false;
    }
    if FUNCTIONS.iter().any(|f| lower.contains(&format!("{f}("))) {
        return true;
    }
    if (lower.contains(" of ") && lower.contains('%')) || lower.contains(" mod ") {
        return true;
    }
    let has_op = s.chars().any(|c| "+-*/^%!×÷()".contains(c));
    let plain_negative = s.starts_with('-') && s[1..].trim().parse::<f64>().is_ok();
    has_op && !plain_negative
}

pub fn eval(input: &str) -> Option<f64> {
    let s = input.trim().trim_end_matches('=').trim();
    let lower = s.to_lowercase();
    if let Some(i) = lower.find("% of ") {
        let (a, b) = (eval(&s[..i])?, eval(&s[i + 5..])?);
        return finite(a / 100.0 * b);
    }
    let toks = tokenize(s)?;
    let mut p = 0usize;
    let v = expr(&toks, &mut p)?;
    if toks[p] != Tok::End {
        return None;
    }
    finite(v.num())
}

fn finite(v: f64) -> Option<f64> {
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 0x.. / 0b..
        if ch == '0' && i + 1 < c.len() && (c[i + 1] == 'x' || c[i + 1] == 'X') {
            let mut j = i + 2;
            while j < c.len() && c[j].is_ascii_hexdigit() {
                j += 1;
            }
            let h: String = c[i + 2..j].iter().collect();
            out.push(Tok::Num(i64::from_str_radix(&h, 16).ok()? as f64));
            i = j;
            continue;
        }
        if ch == '0' && i + 2 < c.len() && (c[i + 1] == 'b' || c[i + 1] == 'B') && (c[i + 2] == '0' || c[i + 2] == '1') {
            let mut j = i + 2;
            while j < c.len() && (c[j] == '0' || c[j] == '1') {
                j += 1;
            }
            let b: String = c[i + 2..j].iter().collect();
            out.push(Tok::Num(i64::from_str_radix(&b, 2).ok()? as f64));
            i = j;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let mut num = String::new();
            let mut dot = false;
            while i < c.len() {
                let d = c[i];
                if d.is_ascii_digit() {
                    num.push(d);
                    i += 1;
                } else if d == '.' && !dot {
                    dot = true;
                    num.push('.');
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
                        num.push('.');
                        i += 1;
                    } else {
                        break;
                    }
                } else if (d == 'e' || d == 'E')
                    && i + 1 < c.len()
                    && (c[i + 1].is_ascii_digit()
                        || ((c[i + 1] == '-' || c[i + 1] == '+') && i + 2 < c.len() && c[i + 2].is_ascii_digit()))
                {
                    num.push('e');
                    i += 1;
                    if c[i] == '-' || c[i] == '+' {
                        num.push(c[i]);
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            out.push(Tok::Num(num.parse().ok()?));
            continue;
        }
        if ch.is_alphabetic() || ch == 'π' {
            let mut j = i;
            while j < c.len() && (c[j].is_alphanumeric() || c[j] == 'π') {
                j += 1;
            }
            out.push(Tok::Ident(c[i..j].iter().collect::<String>().to_lowercase()));
            i = j;
            continue;
        }
        match ch {
            '(' | '[' => out.push(Tok::LParen),
            ')' | ']' => out.push(Tok::RParen),
            ',' | ';' => out.push(Tok::Comma),
            '*' => {
                if i + 1 < c.len() && c[i + 1] == '*' {
                    out.push(Tok::Op('^'));
                    i += 1;
                } else {
                    out.push(Tok::Op('*'))
                }
            }
            '×' | '·' => out.push(Tok::Op('*')),
            '÷' => out.push(Tok::Op('/')),
            '−' => out.push(Tok::Op('-')),
            '+' | '-' | '/' | '^' | '%' | '!' | '°' => out.push(Tok::Op(ch)),
            _ => return None,
        }
        i += 1;
    }
    out.push(Tok::End);
    Some(out)
}

fn expr(t: &[Tok], p: &mut usize) -> Option<Val> {
    let mut left = term(t, p)?;
    while let Tok::Op(op @ ('+' | '-')) = t[*p] {
        *p += 1;
        let right = term(t, p)?;
        let r = if right.pct { left.num() * right.v / 100.0 } else { right.num() }; // 80 + 15% = 92
        left = Val::n(if op == '+' { left.num() + r } else { left.num() - r });
    }
    Some(left)
}

fn starts_operand(k: &Tok) -> bool {
    match k {
        Tok::Num(_) | Tok::LParen => true,
        Tok::Ident(s) => s != "mod" && s != "of",
        _ => false,
    }
}

fn term(t: &[Tok], p: &mut usize) -> Option<Val> {
    let mut left = unary(t, p)?;
    loop {
        match &t[*p] {
            Tok::Op(op @ ('*' | '/')) => {
                let op = *op;
                *p += 1;
                let r = unary(t, p)?;
                left = Val::n(if op == '*' { left.num() * r.num() } else { left.num() / r.num() });
            }
            Tok::Ident(s) if s == "mod" => {
                *p += 1;
                let r = unary(t, p)?;
                left = Val::n(left.num().rem_euclid(r.num()));
            }
            k if starts_operand(k) => {
                let r = unary(t, p)?; // implicit multiplication
                left = Val::n(left.num() * r.num());
            }
            _ => return Some(left),
        }
    }
}

fn unary(t: &[Tok], p: &mut usize) -> Option<Val> {
    match t[*p] {
        Tok::Op('-') => {
            *p += 1;
            let v = unary(t, p)?;
            Some(Val { v: -v.v, pct: v.pct })
        }
        Tok::Op('+') => {
            *p += 1;
            unary(t, p)
        }
        _ => power(t, p),
    }
}

fn power(t: &[Tok], p: &mut usize) -> Option<Val> {
    let b = postfix(t, p)?;
    if t[*p] == Tok::Op('^') {
        *p += 1;
        let e = unary(t, p)?;
        return Some(Val::n(b.num().powf(e.num())));
    }
    Some(b)
}

fn postfix(t: &[Tok], p: &mut usize) -> Option<Val> {
    let mut v = primary(t, p)?;
    while let Tok::Op(op @ ('!' | '%' | '°')) = t[*p] {
        *p += 1;
        v = match op {
            '!' => Val::n(factorial(v.num())),
            '°' => Val::n(v.num().to_radians()),
            _ => {
                // "17 % 5" (modulo) vs "15%" (percent)
                if starts_operand(&t[*p]) && t[*p] != Tok::LParen {
                    let r = unary(t, p)?;
                    Val::n(v.num() % r.num())
                } else {
                    Val { v: v.num(), pct: true }
                }
            }
        };
    }
    Some(v)
}

fn primary(t: &[Tok], p: &mut usize) -> Option<Val> {
    match &t[*p] {
        Tok::Num(n) => {
            *p += 1;
            Some(Val::n(*n))
        }
        Tok::LParen => {
            *p += 1;
            let v = expr(t, p)?;
            if t[*p] == Tok::RParen {
                *p += 1; // tolerate a missing ')' while typing
            }
            Some(v)
        }
        Tok::Ident(name) => {
            let name = name.clone();
            *p += 1;
            let constant = match name.as_str() {
                "pi" | "π" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                "tau" | "τ" => Some(std::f64::consts::TAU),
                "phi" | "φ" => Some((1.0 + 5f64.sqrt()) / 2.0),
                "ans" => Some(ANS.with(|a| a.get())),
                _ => None,
            };
            if let Some(c) = constant {
                return Some(Val::n(c));
            }
            if !FUNCTIONS.contains(&name.as_str()) {
                return None;
            }
            let mut args = Vec::new();
            if t[*p] == Tok::LParen {
                *p += 1;
                if t[*p] != Tok::RParen {
                    args.push(expr(t, p)?.num());
                    while t[*p] == Tok::Comma {
                        *p += 1;
                        args.push(expr(t, p)?.num());
                    }
                }
                if t[*p] == Tok::RParen {
                    *p += 1;
                }
            } else {
                args.push(power(t, p)?.num()); // "sqrt 16"
            }
            call(&name, &args).map(Val::n)
        }
        _ => None,
    }
}

fn call(f: &str, a: &[f64]) -> Option<f64> {
    let x = *a.first()?;
    let y = a.get(1).copied();
    Some(match f {
        "sqrt" => x.sqrt(),
        "cbrt" => x.cbrt(),
        "root" => y.map(|n| x.powf(1.0 / n)).unwrap_or(x.sqrt()),
        "abs" => x.abs(),
        "sin" => x.sin(),
        "cos" => x.cos(),
        "tan" => x.tan(),
        "asin" => x.asin(),
        "acos" => x.acos(),
        "atan" => y.map(|y| x.atan2(y)).unwrap_or(x.atan()),
        "sinh" => x.sinh(),
        "cosh" => x.cosh(),
        "tanh" => x.tanh(),
        "ln" => x.ln(),
        "log" => y.map(|b| x.log(b)).unwrap_or(x.log10()),
        "log2" => x.log2(),
        "log10" => x.log10(),
        "exp" => x.exp(),
        "floor" => x.floor(),
        "ceil" => x.ceil(),
        "round" => match y {
            Some(d) => {
                let m = 10f64.powi(d as i32);
                (x * m).round() / m
            }
            None => x.round(),
        },
        "min" => a.iter().cloned().fold(f64::INFINITY, f64::min),
        "max" => a.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        "avg" => a.iter().sum::<f64>() / a.len() as f64,
        "sum" => a.iter().sum(),
        "pow" => x.powf(y.unwrap_or(2.0)),
        "sign" => x.signum(),
        "fact" => factorial(x),
        "deg" => x.to_degrees(),
        "rad" => x.to_radians(),
        _ => return None,
    })
}

fn factorial(n: f64) -> f64 {
    if n < 0.0 || n.fract() != 0.0 {
        return gamma(n + 1.0);
    }
    if n > 170.0 {
        return f64::INFINITY;
    }
    (2..=n as u64).fold(1.0, |acc, i| acc * i as f64)
}

fn gamma(x: f64) -> f64 {
    if x < 0.5 {
        return std::f64::consts::PI / ((std::f64::consts::PI * x).sin() * gamma(1.0 - x));
    }
    let g = [
        0.999_999_999_999_809_9, 676.520_368_121_885_1, -1_259.139_216_722_402_8, 771.323_428_777_653_1,
        -176.615_029_162_140_6, 12.507_343_278_686_905, -0.138_571_095_265_720_12, 9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = x - 1.0;
    let t = x + 7.5;
    let mut a = g[0];
    for (i, gi) in g.iter().enumerate().skip(1) {
        a += gi / (x + i as f64);
    }
    (2.0 * std::f64::consts::PI).sqrt() * t.powf(x + 0.5) * (-t).exp() * a
}

/// Human formatting: thin grouping, up to 10 decimals, scientific for huge/tiny numbers.
pub fn format(v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() { "NaN".into() } else if v > 0.0 { "∞".into() } else { "-∞".into() };
    }
    let av = v.abs();
    if av != 0.0 && (av >= 1e15 || av < 1e-7) {
        return format!("{v:.6e}").replace("e", "×10^");
    }
    let r = (v * 1e10).round() / 1e10;
    let s = format!("{r:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let (neg, digits) = if let Some(d) = int.strip_prefix('-') { (true, d) } else { (false, int) };
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push('\u{202F}'); // narrow no-break space
        }
        grouped.push(ch);
    }
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&grouped);
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

/// Plain machine-readable form for copying.
pub fn plain(v: f64) -> String {
    let r = (v * 1e12).round() / 1e12;
    let s = format!("{r:.12}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(s: &str) -> f64 {
        eval(s).unwrap_or(f64::NAN)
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
        assert!(looks_like_math("2+2"));
        assert!(!looks_like_math("-5"));
        assert!(!looks_like_math("chrome"));
        assert_eq!(format(1234567.5), "1\u{202F}234\u{202F}567.5");
        assert_eq!(plain(0.1 + 0.2), "0.3");
    }
}
