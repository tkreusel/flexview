//! Tokenizing and argument helpers shared by all commands.

use std::collections::HashMap;

use flexview_core::atomspec::{self, Spec};

use crate::CmdError;

/// Split on whitespace, honoring single/double quotes (quotes are removed).
pub fn tokenize(text: &str) -> Result<Vec<String>, CmdError> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut in_tok = false;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                in_tok = true;
            }
            None if c.is_whitespace() => {
                if in_tok {
                    toks.push(std::mem::take(&mut cur));
                    in_tok = false;
                }
            }
            None => {
                cur.push(c);
                in_tok = true;
            }
        }
    }
    if quote.is_some() {
        return Err(CmdError::Usage("unterminated quote".into()));
    }
    if in_tok {
        toks.push(cur);
    }
    Ok(toks)
}

/// Split a command line into commands at `;` outside quotes.
pub fn split_commands(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == ';' => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            None => {}
        }
    }
    out.push(&text[start..]);
    out.into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub struct Args {
    toks: Vec<String>,
    pos: usize,
}

impl Args {
    pub fn new(toks: Vec<String>) -> Self {
        Args { toks, pos: 0 }
    }

    pub fn peek(&self) -> Option<&str> {
        self.toks.get(self.pos).map(String::as_str)
    }

    pub fn take(&mut self) -> Option<String> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    /// Consume the next token if it equals `word` (case-insensitive).
    pub fn eat(&mut self, word: &str) -> bool {
        if self.peek().is_some_and(|t| t.eq_ignore_ascii_case(word)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    pub fn rest(&mut self) -> Vec<String> {
        let r = self.toks[self.pos..].to_vec();
        self.pos = self.toks.len();
        r
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.toks.len()
    }

    /// Consume the longest run of tokens that look like an atom specifier.
    /// `None` when there is none (commands then usually mean "everything").
    pub fn spec(&mut self) -> Result<Option<Spec>, CmdError> {
        Ok(self.spec_with_text()?.map(|(spec, _)| spec))
    }

    /// [`Self::spec`] and the text it was written as (for log messages).
    pub fn spec_with_text(&mut self) -> Result<Option<(Spec, String)>, CmdError> {
        self.spec_until(|_| false)
    }

    /// Like [`Self::spec`], but a token that `is_value` accepts is left
    /// for the caller when it ends the spec run and nothing that
    /// `is_value` accepts follows: `color sel #808080` reads `#808080` as
    /// the color, not as model 808080.
    pub fn spec_before_value(
        &mut self,
        is_value: impl Fn(&str) -> bool,
    ) -> Result<Option<Spec>, CmdError> {
        Ok(self.spec_until(is_value)?.map(|(spec, _)| spec))
    }

    fn spec_until(
        &mut self,
        is_value: impl Fn(&str) -> bool,
    ) -> Result<Option<(Spec, String)>, CmdError> {
        let start = self.pos;
        while self.peek().is_some_and(atomspec::is_spec_token) {
            self.pos += 1;
        }
        if self.pos > start
            && is_value(&self.toks[self.pos - 1])
            && !self.peek().is_some_and(&is_value)
        {
            self.pos -= 1;
        }
        if self.pos == start {
            return Ok(None);
        }
        let text = self.toks[start..self.pos].join(" ");
        let spec = atomspec::parse(&text)?;
        Ok(Some((spec, text)))
    }

    /// Parse the remaining tokens as `keyword value` pairs. Keywords are
    /// case-insensitive and must be in `allowed` (given in camelCase as in
    /// ChimeraX; the returned map uses the lowercase form).
    pub fn keywords(&mut self, allowed: &[&str]) -> Result<Keywords, CmdError> {
        let mut map = HashMap::new();
        while let Some(k) = self.take() {
            let key = allowed
                .iter()
                .find(|a| a.eq_ignore_ascii_case(&k))
                .ok_or_else(|| {
                    CmdError::Usage(format!(
                        "unexpected \"{k}\"{}",
                        if allowed.is_empty() {
                            String::new()
                        } else {
                            format!("; keywords are: {}", allowed.join(", "))
                        }
                    ))
                })?;
            let v = self
                .take()
                .ok_or_else(|| CmdError::Usage(format!("missing value for {key}")))?;
            map.insert(key.to_ascii_lowercase(), v);
        }
        Ok(Keywords(map))
    }

    pub fn finish(&self) -> Result<(), CmdError> {
        match self.peek() {
            None => Ok(()),
            Some(t) => Err(CmdError::Usage(format!("unexpected \"{t}\""))),
        }
    }
}

pub struct Keywords(HashMap<String, String>);

impl Keywords {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.0.get(&key.to_ascii_lowercase()).map(String::as_str)
    }

    pub fn parse<T: std::str::FromStr>(&self, key: &str) -> Result<Option<T>, CmdError> {
        self.str(key)
            .map(|v| {
                v.parse()
                    .map_err(|_| CmdError::Usage(format!("bad value \"{v}\" for {key}")))
            })
            .transpose()
    }
}

pub fn parse_bool(s: &str) -> Result<bool, CmdError> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "t" | "1" | "on" | "yes" => Ok(true),
        "false" | "f" | "0" | "off" | "no" => Ok(false),
        _ => Err(CmdError::Usage(format!("expected true/false, got \"{s}\""))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_quotes() {
        assert_eq!(
            tokenize(r#"open "my designs/a b.pdb" x"#).unwrap(),
            vec!["open", "my designs/a b.pdb", "x"]
        );
        assert_eq!(tokenize("a ''").unwrap(), vec!["a", ""]);
        assert!(tokenize("open \"x").is_err());
    }

    #[test]
    fn split() {
        assert_eq!(
            split_commands("open a; view ;; tile"),
            vec!["open a", "view", "tile"]
        );
        assert_eq!(
            split_commands("open 'a;b'; view"),
            vec!["open 'a;b'", "view"]
        );
    }

    #[test]
    fn spec_then_keywords() {
        let mut a = Args::new(tokenize("#1/A :5-9 & protein palette alphafold").unwrap());
        assert!(a.spec().unwrap().is_some());
        let kw = a.keywords(&["palette"]).unwrap();
        assert_eq!(kw.str("PALETTE"), Some("alphafold"));
    }
}
