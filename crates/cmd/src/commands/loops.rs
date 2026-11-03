//! `for var in values: commands`: loop without writing a script.
//!
//! The commands are the rest of the line (semicolons included, like
//! `alias`). In them, `{var}` is replaced by the value, `{var+50}` by
//! arithmetic on it, `{var:03}` zero-pads to width 3, `{x:.2}` gives two
//! decimals. Braces naming other variables are left for inner loops.

use super::{require_models, resolve};
use crate::{CmdError, Session};

/// More values than this is almost certainly a typo.
const MAX_VALUES: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Int(i64),
    Float(f64),
    Text(String),
}

impl Value {
    fn number(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            Value::Text(t) => t.parse().ok(),
        }
    }

    fn int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(_) => None,
            Value::Text(t) => t.parse().ok(),
        }
    }

    fn display(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => format!("{f}"),
            Value::Text(t) => t.clone(),
        }
    }
}

/// Handle a whole `for …` line.
pub fn for_line(s: &mut Session, text: &str, depth: usize) -> Result<(), CmdError> {
    if depth > 32 {
        return Err(CmdError::Failed("loops nested more than 32 deep".into()));
    }
    let rest = text.trim_start()["for".len()..].trim_start();
    let (var, rest) = rest
        .split_once(char::is_whitespace)
        .ok_or_else(|| usage("missing variable"))?;
    if var.is_empty() || !var.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(usage(&format!("bad variable name \"{var}\"")));
    }
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("in")
        .filter(|r| r.starts_with(char::is_whitespace))
        .ok_or_else(|| usage("expected \"in\""))?;
    let colon = body_colon(rest).ok_or_else(|| usage("expected \":\" before the commands"))?;
    let (values_text, body) = (rest[..colon].trim(), rest[colon + 1..].trim());
    if body.is_empty() {
        return Err(usage("no commands after \":\""));
    }
    let values = values(s, values_text)?;
    for v in &values {
        let commands = substitute(body, var, v)?;
        crate::run_depth(s, &commands, depth + 1)
            .map_err(|e| CmdError::Failed(format!("for {var} = {}: {e}", v.display())))?;
    }
    Ok(())
}

fn usage(msg: &str) -> CmdError {
    CmdError::Usage(format!("{msg}\nUsage: for var in values: commands"))
}

/// Byte offset of the `:` that ends the values: the first one followed by
/// whitespace or the end, outside quotes and parentheses (so `C:\x`,
/// `"a:b"` and `range(…)` are fine).
fn body_colon(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut quote = None;
    let mut parens = 0i32;
    for (i, &c) in b.iter().enumerate() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                b'"' | b'\'' => quote = Some(c),
                b'(' => parens += 1,
                b')' => parens -= 1,
                b':' if parens == 0 && b.get(i + 1).is_none_or(|n| n.is_ascii_whitespace()) => {
                    return Some(i);
                }
                _ => {}
            },
        }
    }
    None
}

/// `1-100`, `range(a, b, step)`, `models`, `#2-50`, `"files/*.pdb"`,
/// or a list of numbers, ranges and words separated by commas or spaces.
fn values(s: &Session, text: &str) -> Result<Vec<Value>, CmdError> {
    let bad = |m: String| CmdError::Usage(format!("{m}\nUsage: for var in values: commands"));
    if let Some(args) = text
        .strip_prefix("range(")
        .and_then(|t| t.strip_suffix(')'))
    {
        let nums: Vec<i64> = args
            .split(',')
            .map(|a| {
                a.trim()
                    .parse()
                    .map_err(|_| bad(format!("bad range \"{text}\"")))
            })
            .collect::<Result<_, _>>()?;
        let (start, stop, step) = match nums.as_slice() {
            [stop] => (0, *stop, 1),
            [start, stop] => (*start, *stop, 1),
            [start, stop, step] if *step != 0 => (*start, *stop, *step),
            _ => return Err(bad(format!("bad range \"{text}\""))),
        };
        let count = if step > 0 {
            (stop - start + step - 1).max(0) / step
        } else {
            (start - stop - step - 1).max(0) / -step
        };
        if count as usize > MAX_VALUES {
            return Err(bad(format!("{count} values is too many")));
        }
        return Ok((0..count).map(|k| Value::Int(start + k * step)).collect());
    }
    if text.eq_ignore_ascii_case("models") {
        return Ok(s
            .scene
            .ids()
            .into_iter()
            .map(|id| Value::Text(id.to_string()[1..].to_string()))
            .collect());
    }
    if text.starts_with('#') {
        let spec = flexview_core::atomspec::parse(text)?;
        let ids = require_models(&resolve(s, Some(&spec)))?;
        return Ok(ids
            .into_iter()
            .map(|id| Value::Text(id.to_string()[1..].to_string()))
            .collect());
    }
    let words = crate::args::tokenize(&text.replace(',', " "))?;
    let mut out = Vec::new();
    for w in words {
        if w.contains(['*', '?', '[']) {
            let files = super::files::expand(s, &w)?;
            out.extend(
                files
                    .into_iter()
                    .map(|p| Value::Text(p.display().to_string())),
            );
        } else if let Some((a, b)) = w
            .split_once('-')
            .and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?)))
        {
            if (a - b).unsigned_abs() as usize >= MAX_VALUES {
                return Err(bad(format!("{w} is too many values")));
            }
            if a <= b {
                out.extend((a..=b).map(Value::Int));
            } else {
                out.extend((b..=a).rev().map(Value::Int));
            }
        } else if let Ok(i) = w.parse::<i64>() {
            out.push(Value::Int(i));
        } else if let Ok(f) = w.parse::<f64>() {
            out.push(Value::Float(f));
        } else {
            out.push(Value::Text(w));
        }
        if out.len() > MAX_VALUES {
            return Err(bad(format!("more than {MAX_VALUES} values")));
        }
    }
    if out.is_empty() {
        return Err(bad("no values to loop over".into()));
    }
    Ok(out)
}

/// Replace `{expr}` / `{expr:format}` that use `var`; `{{` is a literal `{`.
fn substitute(body: &str, var: &str, value: &Value) -> Result<String, CmdError> {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(r) = after.strip_prefix('{') {
            out.push_str("{{");
            rest = r;
            continue;
        }
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return Ok(out);
        };
        let inner = &after[..close];
        let (expr, format) = match inner.split_once(':') {
            Some((e, f)) => (e, Some(f)),
            None => (inner, None),
        };
        match eval(expr, var, value) {
            Ok(v) => out.push_str(&format_value(&v, format)?),
            // Another variable (an inner loop's): leave it.
            Err(EvalError::Unknown) => out.push_str(&rest[open..open + close + 2]),
            Err(EvalError::Bad(m)) => {
                return Err(CmdError::Failed(format!("in {{{inner}}}: {m}")));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `03` (zero-pad to width 3), `5` (pad with spaces), `.2` / `.2f`
/// (decimals), `03d`.
fn format_value(v: &Value, format: Option<&str>) -> Result<String, CmdError> {
    let Some(f) = format else {
        return Ok(v.display());
    };
    let f = f.trim().trim_end_matches(['d', 'f']);
    let (width, precision) = match f.split_once('.') {
        Some((w, p)) => (w, Some(p)),
        None => (f, None),
    };
    let zero = width.starts_with('0');
    let width: usize = if width.is_empty() {
        0
    } else {
        width
            .parse()
            .map_err(|_| CmdError::Failed(format!("bad format \"{f}\"")))?
    };
    let text = match precision {
        Some(p) => {
            let p: usize = p
                .parse()
                .map_err(|_| CmdError::Failed(format!("bad format \"{f}\"")))?;
            let x = v
                .number()
                .ok_or_else(|| CmdError::Failed(format!("\"{}\" is not a number", v.display())))?;
            format!("{x:.p$}")
        }
        None => v.display(),
    };
    Ok(if zero {
        match text.strip_prefix('-') {
            Some(digits) => format!("-{digits:0>w$}", w = width.saturating_sub(1)),
            None => format!("{text:0>width$}"),
        }
    } else {
        format!("{text:>width$}")
    })
}

#[derive(Debug)]
enum EvalError {
    /// Names a variable other than the loop's.
    Unknown,
    Bad(String),
}

/// Arithmetic: numbers, the loop variable, `+ - * / // %`, parentheses.
/// A lone variable keeps its text (model `1.3`, file paths).
fn eval(expr: &str, var: &str, value: &Value) -> Result<Value, EvalError> {
    let expr = expr.trim();
    if expr == var {
        return Ok(value.clone());
    }
    let mut p = Parser {
        s: expr.as_bytes(),
        i: 0,
        var,
        value,
    };
    let v = p.sum()?;
    p.ws();
    if p.i != p.s.len() {
        // Not arithmetic: probably not ours (e.g. other braces).
        return Err(if p.mentions_var() {
            EvalError::Bad(format!("cannot read \"{expr}\""))
        } else {
            EvalError::Unknown
        });
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    var: &'a str,
    value: &'a Value,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn mentions_var(&self) -> bool {
        std::str::from_utf8(self.s).is_ok_and(|t| {
            t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w == self.var)
        })
    }

    fn sum(&mut self) -> Result<Value, EvalError> {
        let mut acc = self.product()?;
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'+') => {
                    self.i += 1;
                    let r = self.product()?;
                    acc = arith(&acc, &r, '+')?;
                }
                Some(b'-') => {
                    self.i += 1;
                    let r = self.product()?;
                    acc = arith(&acc, &r, '-')?;
                }
                _ => return Ok(acc),
            }
        }
    }

    fn product(&mut self) -> Result<Value, EvalError> {
        let mut acc = self.factor()?;
        loop {
            self.ws();
            let op = match (self.s.get(self.i), self.s.get(self.i + 1)) {
                (Some(b'/'), Some(b'/')) => {
                    self.i += 2;
                    'f'
                }
                (Some(b'*'), _) => {
                    self.i += 1;
                    '*'
                }
                (Some(b'/'), _) => {
                    self.i += 1;
                    '/'
                }
                (Some(b'%'), _) => {
                    self.i += 1;
                    '%'
                }
                _ => return Ok(acc),
            };
            let r = self.factor()?;
            acc = arith(&acc, &r, op)?;
        }
    }

    fn factor(&mut self) -> Result<Value, EvalError> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'-') => {
                self.i += 1;
                let v = self.factor()?;
                arith(&Value::Int(0), &v, '-')
            }
            Some(b'(') => {
                self.i += 1;
                let v = self.sum()?;
                self.ws();
                if self.s.get(self.i) != Some(&b')') {
                    return Err(EvalError::Bad("missing \")\"".into()));
                }
                self.i += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || *c == b'.' => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
                if let Ok(i) = t.parse::<i64>() {
                    Ok(Value::Int(i))
                } else {
                    t.parse::<f64>()
                        .map(Value::Float)
                        .map_err(|_| EvalError::Bad(format!("bad number \"{t}\"")))
                }
            }
            Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
                if name == self.var {
                    Ok(self.value.clone())
                } else {
                    Err(EvalError::Unknown)
                }
            }
            _ => Err(if self.mentions_var() {
                EvalError::Bad("expected a number or variable".into())
            } else {
                EvalError::Unknown
            }),
        }
    }
}

fn arith(a: &Value, b: &Value, op: char) -> Result<Value, EvalError> {
    let not_number = |v: &Value| EvalError::Bad(format!("\"{}\" is not a number", v.display()));
    if let (Some(x), Some(y)) = (a.int(), b.int()) {
        return Ok(match op {
            '+' => Value::Int(x + y),
            '-' => Value::Int(x - y),
            '*' => Value::Int(x * y),
            '/' if y == 0 => return Err(EvalError::Bad("division by zero".into())),
            '/' => Value::Float(x as f64 / y as f64),
            'f' | '%' if y == 0 => return Err(EvalError::Bad("division by zero".into())),
            'f' => Value::Int(x.div_euclid(y)),
            _ => Value::Int(x.rem_euclid(y)),
        });
    }
    let x = a.number().ok_or_else(|| not_number(a))?;
    let y = b.number().ok_or_else(|| not_number(b))?;
    Ok(Value::Float(match op {
        '+' => x + y,
        '-' => x - y,
        '*' => x * y,
        '/' => x / y,
        'f' => (x / y).floor(),
        _ => x.rem_euclid(y),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(body: &str, v: Value) -> String {
        substitute(body, "i", &v).unwrap()
    }

    #[test]
    fn substitution_and_formats() {
        assert_eq!(sub("mm #{i} to #1", Value::Int(7)), "mm #7 to #1");
        assert_eq!(sub("mm #{i+50} to #{i}", Value::Int(2)), "mm #52 to #2");
        assert_eq!(sub("save m_{i:03}.png", Value::Int(7)), "save m_007.png");
        assert_eq!(sub("{i*2 - 1} {(i+1)//2} {i%3}", Value::Int(5)), "9 3 2");
        assert_eq!(sub("{i/4:.2}", Value::Int(5)), "1.25");
        assert_eq!(sub("#{i}", Value::Text("1.3".into())), "#1.3");
        // Another loop's variable and doubled braces stay.
        assert_eq!(sub("#{i}/{j}", Value::Int(1)), "#1/{j}");
        assert_eq!(sub("{{i}}", Value::Int(1)), "{{i}}");
        assert!(substitute("{i+1}", "i", &Value::Text("a".into())).is_err());
    }

    #[test]
    fn colon_ends_values() {
        assert_eq!(body_colon("1-5: x"), Some(3));
        assert_eq!(body_colon("\"C:\\d/*.pdb\": open"), Some(12));
        assert_eq!(body_colon("range(1, 3):x"), None);
        assert_eq!(body_colon("range(1, 3): x"), Some(11));
    }

    #[test]
    fn value_lists() {
        let s = Session::new();
        let ints = |t: &str| -> Vec<Value> { values(&s, t).unwrap() };
        assert_eq!(
            ints("1-3"),
            vec![Value::Int(1), Value::Int(2), Value::Int(3)]
        );
        assert_eq!(ints("3-1")[0], Value::Int(3));
        assert_eq!(
            ints("range(0, 10, 4)"),
            vec![Value::Int(0), Value::Int(4), Value::Int(8)]
        );
        assert_eq!(ints("range(3, 0, -1)").len(), 3);
        assert_eq!(ints("range(2)").len(), 2);
        assert_eq!(ints("1,5 9").len(), 3);
        assert_eq!(ints("red,blue")[1], Value::Text("blue".into()));
        assert!(values(&s, "range(1,2,0)").is_err());
        assert!(values(&s, "1-99999999").is_err());
    }
}
