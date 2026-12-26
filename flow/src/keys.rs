//! How a library function uses the text of a key.
//!
//! `h.Set("x-user", v)` and `h.Get("X-User")` of an HTTP header mean one key:
//! the functions write each header name in one form. Metadata of gRPC has its
//! keys in small letters. A row of a catalog states this at the key:
//! `{Header(Arg(1))}`, `{Lower(Arg(1))}`; `{Arg(1)}` is the key as it is.

use std::collections::{BTreeSet, HashMap};

use crate::ir::Program;

#[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum KeyText {
    #[default]
    Plain,
    /// The name of an HTTP header: a capital letter at the start and after
    /// each `-`, all other letters small.
    Header,
    /// In small letters.
    Lower,
}

impl KeyText {
    /// `Header(Arg(1))` is `Header` and `Arg(1)`.
    pub fn parse(s: &str) -> (KeyText, &str) {
        for (name, form) in [("Header(", KeyText::Header), ("Lower(", KeyText::Lower)] {
            if let Some(arg) = s.strip_prefix(name).and_then(|s| s.strip_suffix(')')) {
                return (form, arg);
            }
        }
        (KeyText::Plain, s)
    }

    fn of(self, s: &str) -> String {
        match self {
            KeyText::Plain => s.to_string(),
            KeyText::Lower => s.to_lowercase(),
            // a text that cannot be a header name stays as it is
            KeyText::Header if !s.bytes().all(is_header_byte) => s.to_string(),
            KeyText::Header => {
                let mut start = true;
                let mut next = |c: char| {
                    let c = if start {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    };
                    start = c == '-';
                    c
                };
                s.chars().map(&mut next).collect()
            }
        }
    }
}

/// The bytes that RFC 7230 allows in the name of a header.
fn is_header_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// The constants that the forms make of other constants of a program.
#[derive(Clone, Debug, Default)]
pub struct KeyTexts(HashMap<(KeyText, u32), u32>);

impl KeyTexts {
    pub fn new(prog: &mut Program, forms: &BTreeSet<KeyText>) -> KeyTexts {
        let mut out = HashMap::new();
        if forms.iter().all(|f| *f == KeyText::Plain) {
            return KeyTexts(out);
        }
        let old = prog.consts.len();
        let mut ids: HashMap<String, u32> = HashMap::new();
        for (i, text) in prog.consts.iter().enumerate() {
            ids.entry(text.clone()).or_insert(i as u32);
        }
        for form in forms {
            for i in 0..old {
                let text = form.of(&prog.consts[i]);
                if text == prog.consts[i] {
                    continue;
                }
                let next = prog.consts.len() as u32;
                let id = *ids.entry(text.clone()).or_insert(next);
                if id == next {
                    prog.consts.push(text);
                }
                out.insert((*form, i as u32), id);
            }
        }
        KeyTexts(out)
    }

    /// The constant that the form makes of the constant `text`.
    pub fn of(&self, form: KeyText, text: u32) -> u32 {
        self.0.get(&(form, text)).copied().unwrap_or(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_header() {
        for (s, want) in [
            ("x-user", "X-User"),
            ("X-USER-id", "X-User-Id"),
            ("Accept", "Accept"),
            ("two words", "two words"),
            ("", ""),
            ("a--b", "A--B"),
        ] {
            assert_eq!(KeyText::Header.of(s), want);
        }
        assert_eq!(KeyText::Lower.of("X-User"), "x-user");
    }

    #[test]
    fn two_texts_of_one_key_are_one_constant() {
        let mut p = Program::new();
        let (a, b, c) = (
            p.constant("x-user"),
            p.constant("X-USER"),
            p.constant("X-User"),
        );
        let other = p.constant("accept");
        let t = KeyTexts::new(&mut p, &[KeyText::Header].into());
        assert_eq!([a, b, c].map(|x| t.of(KeyText::Header, x)), [c, c, c]);
        assert_eq!(p.consts[t.of(KeyText::Header, other) as usize], "Accept");
        assert_eq!(t.of(KeyText::Plain, a), a);
        // a form that no row uses costs nothing
        assert_eq!(t.of(KeyText::Lower, b), b);
    }
}
