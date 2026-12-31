//! Regular expressions sent by a control plane.
//!
//! Envoy defines these in RE2 syntax. The `regex` crate shares RE2's
//! linear-time guarantee, so a hostile pattern cannot backtrack. A pattern can
//! still be large once compiled, so its size is bounded here.

use regex::{Captures, Regex, RegexBuilder};

/// Bound on one compiled program, and separately on its lazy DFA cache.
const SIZE_LIMIT: usize = 1 << 20;

fn compile(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(SIZE_LIMIT)
        .build()
        .map_err(|error| format!("regular expression {pattern:?} is not usable: {error}"))
}

/// A pattern that must match the whole value.
#[derive(Debug)]
pub(super) struct Pattern {
    source: String,
    whole: Regex,
}

impl Pattern {
    pub(super) fn new(source: String) -> Result<Self, String> {
        // Compile the source alone first: `a)|(b` is only valid once wrapped.
        compile(&source)?;
        let whole = compile(&format!("^(?:{source})$"))?;
        Ok(Self { source, whole })
    }

    pub(super) fn matches(&self, value: &str) -> bool {
        self.whole.is_match(value)
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    Group(usize),
}

/// `RegexMatchAndSubstitute`: replace every match, wherever it occurs.
#[derive(Debug)]
pub(super) struct Rewrite {
    pattern: Regex,
    pieces: Vec<Piece>,
}

impl Rewrite {
    /// `substitution` uses RE2's syntax: `\0` to `\9` name capture groups and
    /// `\\` is a backslash.
    pub(super) fn new(pattern: &str, substitution: &str) -> Result<Self, String> {
        let pattern = compile(pattern)?;
        let mut pieces = Vec::new();
        let mut literal = String::new();
        let mut chars = substitution.chars();
        while let Some(char) = chars.next() {
            if char != '\\' {
                literal.push(char);
                continue;
            }
            match chars.next() {
                Some('\\') => literal.push('\\'),
                Some(digit @ '0'..='9') => {
                    let group = usize::from(digit as u8 - b'0');
                    if group >= pattern.captures_len() {
                        return Err(format!("substitution names missing group {group}"));
                    }
                    if !literal.is_empty() {
                        pieces.push(Piece::Text(std::mem::take(&mut literal)));
                    }
                    pieces.push(Piece::Group(group));
                }
                _ => return Err(format!("invalid substitution {substitution:?}")),
            }
        }
        if !literal.is_empty() {
            pieces.push(Piece::Text(literal));
        }
        Ok(Self { pattern, pieces })
    }

    pub(super) fn apply(&self, value: &str) -> String {
        self.pattern
            .replace_all(value, |found: &Captures<'_>| {
                let mut out = String::new();
                for piece in &self.pieces {
                    let text = match piece {
                        Piece::Text(text) => text,
                        Piece::Group(group) => found.get(*group).map_or("", |group| group.as_str()),
                    };
                    out.push_str(text);
                }
                out
            })
            .into_owned()
    }
}

impl PartialEq for Rewrite {
    fn eq(&self, other: &Self) -> bool {
        self.pattern.as_str() == other.pattern.as_str() && self.pieces == other.pieces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(source: &str) -> Pattern {
        Pattern::new(source.to_owned()).unwrap()
    }

    #[test]
    fn a_pattern_covers_the_whole_value() {
        let rule = pattern("/shop\\.[A-Z][a-z]+/Get|/health");
        assert!(rule.matches("/shop.Cart/Get"));
        assert!(rule.matches("/health"));
        assert!(!rule.matches("/shop.Cart/GetAll"));
        assert!(!rule.matches("x/health"));
        assert!(!rule.matches("/health\n"));
        // Case is part of the pattern, never of the matcher around it.
        assert!(pattern("(?i)abc").matches("ABC"));
        assert!(!pattern("abc").matches("ABC"));
    }

    #[test]
    fn unusable_patterns_are_errors() {
        for source in ["(", "a)|(b", "(?=x)", "(a)\\1", "(?x)a # open"] {
            assert!(Pattern::new(source.to_owned()).is_err(), "{source}");
        }
        let error = Pattern::new("(?:a{1000}){1000}".to_owned()).unwrap_err();
        assert!(error.contains("size limit"), "{error}");
    }

    #[test]
    fn rewrites_use_re2_substitutions() {
        let user = Rewrite::new("^user-(\\d+)-.*$", "\\1").unwrap();
        assert_eq!(user.apply("user-42-abc"), "42");
        assert_eq!(user.apply("guest"), "guest");
        assert_eq!(
            Rewrite::new("b", "$0\\\\").unwrap().apply("abcb"),
            "a$0\\c$0\\"
        );
        assert_eq!(Rewrite::new("a(x)?", "[\\0\\1]").unwrap().apply("a"), "[a]");
        for bad in ["\\1", "\\x", "end\\"] {
            assert!(Rewrite::new("a", bad).is_err(), "{bad}");
        }
    }
}
