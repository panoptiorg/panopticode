//! Reads source code without a parser. A formatter gives the code of each language a fixed layout, and the indentation
//! shows what is inside of what.

use super::super::ask::first_letters;
use regex::Regex;

/// The statement that starts at this line, at most four lines.
pub fn statement(lines: &[String], line: u32) -> String {
    let mut text = String::new();
    for part in lines.iter().skip((line as usize).saturating_sub(1)).take(4) {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part.trim());
        let is_closed = text.matches('(').count() <= text.matches(')').count();
        if is_closed && ![",", ".", "&&", "||"].iter().any(|end| text.ends_with(end)) {
            break;
        }
    }
    first_letters(&text, 300).to_string()
}

/// How the code of a language looks.
pub struct Layout {
    pub indentation: fn(&str) -> usize,
    /// A line that starts a branch
    pub branch: Regex,
    /// A function without a name, that code gives to another function
    pub function_value: Regex,
    /// A line that starts a function with a name. The conditions around the function are not looked for
    pub is_function: fn(&str) -> bool,
}

/// Is it one of these words, and not only the start of a longer one?
fn starts_with_word(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| {
        let rest = text.strip_prefix(word);
        rest.is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    })
}

/// The lines above with a smaller indentation that start a branch, from the outside to the inside.
pub fn conditions(lines: &[String], line: u32, layout: &Layout) -> Vec<String> {
    const MOST: usize = 5;
    let line = line as usize;
    if line == 0 || line > lines.len() {
        return Vec::new();
    }
    let indentation = layout.indentation;
    let mut found = Vec::new();
    let mut depth = indentation(&lines[line - 1]);
    let mut in_case = false;
    for number in (0..line - 1).rev() {
        let (raw, text) = (&lines[number], lines[number].trim());
        // `case` can have the indentation of its `switch`
        let is_head =
            in_case && indentation(raw) == depth && starts_with_word(text, &["switch", "select"]);
        if text.is_empty() || raw.starts_with("//") || indentation(raw) >= depth && !is_head {
            continue;
        }
        depth = indentation(raw);
        in_case = starts_with_word(text, &["case", "default"]);
        if (layout.is_function)(raw) {
            break;
        }
        if layout.branch.is_match(text) {
            let is_long = ["if", "case", "for", "switch"]
                .iter()
                .any(|word| text.starts_with(word));
            let whole = is_long && !layout.function_value.is_match(text);
            found.push(if whole {
                statement(lines, number as u32 + 1)
            } else {
                text.to_string()
            });
        } else if layout.function_value.is_match(text) {
            found.push(format!("inside of a function value: {text}"));
        }
    }
    found.truncate(MOST);
    found.reverse();
    found
}
