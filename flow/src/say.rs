//! The lines on stderr about the solve of a function. A thread that solves
//! together with others keeps its lines: the run prints them in the order of a
//! run with one thread.

use std::cell::RefCell;

thread_local! {
    static KEPT: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub fn say(line: String) {
    KEPT.with(|k| match &mut *k.borrow_mut() {
        Some(kept) => kept.push(line),
        None => eprintln!("{line}"),
    })
}

/// This thread keeps its lines from now on. The result is what it kept before.
pub fn keep() -> Vec<String> {
    KEPT.with(|k| k.replace(Some(Vec::new())))
        .unwrap_or_default()
}

/// `eprintln` for the solve of a function.
#[macro_export]
macro_rules! say {
    ($($part:tt)*) => { $crate::say::say(format!($($part)*)) };
}
