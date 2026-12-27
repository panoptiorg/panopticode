//! One finding for each part of a source value.
//!
//! The list keeps one finding for a source and a sink. A request handler is one source, but it reads many
//! fields of its request, and the tables that join services need each field. When this mode is on, the input
//! path of the source is a part of the identity of a finding, and the source text of the finding names it.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

static ON: AtomicBool = AtomicBool::new(false);
static PATHS: RwLock<Vec<String>> = RwLock::new(Vec::new());
/// The low bits of a tagged parameter hold the parameter itself.
const BITS: u32 = 8;
/// A recursive type can make paths of any length; the first items name the field.
const ITEMS: usize = 5;

/// Is the caller of an entry outside of the program? Then the data of a request does not go back into a function of the
/// program that calls the same handler (a generated HTTP gateway, for example): this caller has its own request.
static OUTSIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_outside(on: bool) {
    OUTSIDE.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn outside() -> bool {
    OUTSIDE.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
    PATHS.write().unwrap().clear();
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The source parameter together with the input path (the text of `path_token`).
pub fn tag(param: u32, path: &str) -> u32 {
    if !on() || param >= 1 << BITS {
        return param;
    }
    let short = path.split('.').take(ITEMS).collect::<Vec<_>>().join(".");
    if short.is_empty() || short == "*" || short == "e" {
        return param;
    }
    let mut all = PATHS.write().unwrap();
    let n = all.iter().position(|p| *p == short).unwrap_or_else(|| {
        all.push(short);
        all.len() - 1
    });
    param | (n as u32 + 1) << BITS
}

/// The parameter itself of a tagged parameter.
pub fn param_of(param: u32) -> u32 {
    param & ((1 << BITS) - 1)
}

/// The input path of a tagged parameter; empty for the whole value.
pub fn path_of(param: u32) -> String {
    match param >> BITS {
        0 => String::new(),
        n => PATHS
            .read()
            .unwrap()
            .get(n as usize - 1)
            .cloned()
            .unwrap_or_default(),
    }
}
