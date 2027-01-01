//! The settings of a run: every switch, the limits, the sources and the
//! resources, in one place.
//!
//! `Settings::product()` is what users get. `Settings::bare()` has each
//! switch off and the limits of the library: the start for work on one
//! switch, and for the tests that need a small engine.

use crate::solve::Limits;

/// The values that a run follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sources {
    /// The data of requests, and what the calls and fields of the source rules give.
    All,
    /// Only the data of requests.
    Requests,
}

#[derive(Clone)]
pub struct Settings {
    pub by_field: bool,
    pub outside_callers: bool,
    pub coarse_steps: bool,
    pub format_verbs: bool,
    pub implementers: bool,
    pub long_paths: bool,
    pub own_captures: bool,
    pub join_copies: bool,
    pub sources: Sources,
    /// The sink classes to follow, `a,b` or all but some, `-a,-b`. `None`:
    /// all classes.
    pub classes: Option<String>,
    /// The threads that solve. The result is the same for each number.
    pub threads: usize,
    /// The limits, the memory limit, and the switches that the solver reads.
    pub limits: Limits,
}

/// One switch: its name on the command line and its place in the settings.
pub struct Switch {
    pub name: &'static str,
    pub help: &'static str,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
}

macro_rules! switch {
    ($name:literal, $($field:ident).+, $help:literal) => {
        Switch { name: $name, help: $help, get: |s| s.$($field).+, set: |s, on| s.$($field).+ = on }
    };
}

pub const SWITCHES: &[Switch] = &[
    switch!("by-field", by_field, "One finding for each field of a request, not one for the whole request."),
    switch!("outside-callers", outside_callers, "The caller of an entry is outside of the program: the data of a request does not go back to code that calls the same handler."),
    switch!("coarse-steps", coarse_steps, "A function that is too large is solved again with smaller limits, before it gets the default of a function without a body."),
    switch!("format-verbs", format_verbs, "An operand that a format text prints by its type only (`%T`) is not printed."),
    switch!("implementers", implementers, "An interface call without a known target reaches the types of the program that have the method."),
    switch!("exact-callbacks", limits.exact_callbacks, "The exact model of the call of a function value."),
    switch!("object-writes", limits.object_writes, "A write through one name of an object reaches each place that holds it."),
    switch!("typed-paths", limits.typed_paths, "A text, a number and a bool have no fields."),
    switch!("struct-paths", limits.struct_paths, "A value of a struct type has the fields of this struct and no other part."),
    switch!("object-types", limits.object_types, "The guess at an interface call is the type of the object: one guess for all calls of one object."),
    switch!("long-paths", long_paths, "Field paths of up to eight steps, not four."),
    switch!("function-places", limits.function_places, "A call of a function from a variable or a field reaches the functions that the program puts there."),
    switch!("function-tables", limits.function_tables, "Follow function values that sit in a table or in a field."),
    switch!("wrapped-errors", limits.wrapped_errors, "An unknown function that gets an error can give this error back."),
    switch!("shared-results", limits.shared_results, "Two results of a call, or a result and an argument, can be the same object."),
    switch!("shared-variables", limits.shared_variables, "Two places of package variables can be the same object."),
    switch!("own-captures", own_captures, "Each captured variable has a place of its own."),
    switch!("overwrites", limits.overwrites, "A store replaces the old value of a place."),
    switch!("silent-services", limits.silent_services, "A call of another service without a rule gives nothing back."),
    switch!("exact-signatures", limits.exact_signatures, "A call of a function value runs only functions with the same parameters and results."),
    switch!("skip-covered", limits.skip_covered, "Do not follow a guess that a more general fact covers."),
    switch!("complete-rows-once", limits.complete_rows_once, "A complete route stays in the function where it arises; callers hold no copy."),
    switch!("join-copies", join_copies, "Copies of a function with the same code are solved once."),
    switch!("checked-places", limits.checked_places, "A value that passed a check has the label that the `[[guard]]` rule gives."),
    switch!("exact-sink-rows", limits.exact_sink_rows, "The routes to a sink have a limit of their own."),
    switch!("function-types", limits.function_types, "A call of a function from an unknown place goes on only when the type of the place leads to a function."),
    switch!("count-notes", limits.count_notes, "Each note of an interface call counts as a guess for `most_guesses`."),
];

/// One number that `--limits` can change.
pub struct Limit {
    pub name: &'static str,
    get: fn(&Limits) -> u64,
    set: fn(&mut Limits, u64) -> Result<(), std::num::TryFromIntError>,
}

macro_rules! limit {
    ($field:ident) => {
        Limit {
            name: stringify!($field),
            get: |l| l.$field as u64,
            set: |l, n| {
                l.$field = n.try_into()?;
                Ok(())
            },
        }
    };
}

pub const LIMITS: &[Limit] = &[
    limit!(paths_per_node),
    limit!(paths_per_pair),
    limit!(overflow_rows_per_pair),
    limit!(rows_per_function),
    limit!(walks_alone),
    limit!(guess_ways),
    limit!(most_guesses),
    limit!(open_ports_per_function),
    limit!(opening_depth),
    limit!(facts_per_static),
    limit!(work_per_group),
    limit!(work_per_solve),
    limit!(place_passes),
    limit!(global_steps),
];

/// The first switch works only together with the second one.
const NEEDS: [(&str, &str); 4] = [
    ("overwrites", "object-writes"),
    ("checked-places", "overwrites"),
    ("shared-results", "object-writes"),
    // a place can hold one of several functions, and only the exact binding
    // keeps this guess on the finding
    ("function-places", "exact-callbacks"),
];

impl Settings {
    /// The settings that users get.
    pub fn product() -> Settings {
        let mut s = Settings::bare();
        s.by_field = true;
        s.outside_callers = true;
        s.coarse_steps = true;
        s.format_verbs = true;
        s.implementers = true;
        s.limits.exact_callbacks = true;
        s.limits.object_writes = true;
        s.limits.typed_paths = true;
        s.limits.struct_paths = true;
        s.limits.object_types = true;
        s.long_paths = true;
        s.limits.function_places = true;
        s.limits.function_tables = true;
        s.limits.wrapped_errors = true;
        s.limits.shared_results = true;
        s.limits.shared_variables = true;
        s.own_captures = true;
        s.limits.overwrites = true;
        s.limits.silent_services = true;
        s.limits.exact_signatures = true;
        s.limits.skip_covered = true;
        s.limits.complete_rows_once = true;
        s.join_copies = true;
        s.limits.checked_places = true;
        s.limits.exact_sink_rows = true;
        s.limits.function_types = true;
        s.limits.paths_per_node = 64;
        s.limits.paths_per_pair = 1024;
        s.limits.rows_per_function = 16384;
        s.limits.most_guesses = 2;
        s.set_max_rss_mb(14_000);
        s
    }

    /// Each switch off, and the limits of the library.
    pub fn bare() -> Settings {
        let mut s = Settings {
            by_field: false,
            outside_callers: false,
            coarse_steps: false,
            format_verbs: false,
            implementers: false,
            long_paths: false,
            own_captures: false,
            join_copies: false,
            sources: Sources::All,
            classes: None,
            threads: 1,
            limits: Limits::default(),
        };
        s.set_max_rss_mb(8192);
        s
    }

    /// The settings with this name: `product` or `bare`.
    pub fn named(name: &str) -> Option<Settings> {
        match name {
            "product" => Some(Settings::product()),
            "bare" => Some(Settings::bare()),
            _ => None,
        }
    }

    /// The memory limit in megabytes; 0 is no limit.
    pub fn max_rss_mb(&self) -> u64 {
        self.limits.max_rss_bytes >> 20
    }

    pub fn set_max_rss_mb(&mut self, megabytes: u64) {
        self.limits.max_rss_bytes = megabytes.saturating_mul(1 << 20);
    }

    /// Is this switch on? `None`: there is no such switch.
    pub fn switch(&self, name: &str) -> Option<bool> {
        SWITCHES
            .iter()
            .find(|s| s.name == name)
            .map(|s| (s.get)(self))
    }

    /// Sets a switch by its name on the command line, to `on` or `off`.
    pub fn set_switch(&mut self, name: &str, value: &str) -> Result<(), String> {
        let switch = SWITCHES
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| format!("unknown option --{name}"))?;
        let on = match value {
            "on" => true,
            "off" => false,
            _ => return Err(format!("--{name} needs on or off, got {value}")),
        };
        (switch.set)(self, on);
        Ok(())
    }

    /// Changes limits: `paths_per_pair=32,rows_per_function=16384`.
    pub fn set_limits(&mut self, list: &str) -> Result<(), String> {
        for item in list.split(',').filter(|s| !s.is_empty()) {
            let (name, value) = item
                .split_once('=')
                .ok_or_else(|| format!("--limits needs name=value items, got {item}"))?;
            let limit = LIMITS.iter().find(|l| l.name == name).ok_or_else(|| {
                let names: Vec<&str> = LIMITS.iter().map(|l| l.name).collect();
                format!(
                    "--limits: unknown limit {name}; the limits are {}",
                    names.join(", ")
                )
            })?;
            value
                .parse()
                .ok()
                .and_then(|n: u64| (limit.set)(&mut self.limits, n).ok())
                .ok_or_else(|| format!("--limits {name} needs a number, got {value}"))?;
        }
        Ok(())
    }

    /// Does each switch have the switch that it needs?
    pub fn check(&self) -> Result<(), String> {
        for (name, needed) in NEEDS {
            if self.switch(name) == Some(true) && self.switch(needed) == Some(false) {
                return Err(format!("--{name} on needs --{needed} on"));
            }
        }
        if self.threads == 0 {
            return Err("the settings need one thread or more".to_string());
        }
        Ok(())
    }

    /// Each setting as `name=value`, for a report.
    pub fn list(&self) -> Vec<String> {
        let mut out: Vec<String> = SWITCHES
            .iter()
            .map(|s| format!("{}={}", s.name, if (s.get)(self) { "on" } else { "off" }))
            .collect();
        out.extend(LIMITS.iter().map(|l| match (l.get)(&self.limits) {
            n if n == usize::MAX as u64 => format!("{}=none", l.name),
            n => format!("{}={n}", l.name),
        }));
        let sources = match self.sources {
            Sources::All => "all",
            Sources::Requests => "requests",
        };
        out.push(format!("sources={sources}"));
        out.push(format!(
            "classes={}",
            self.classes.as_deref().unwrap_or("all")
        ));
        out.push(format!("threads={}", self.threads));
        out.push(format!("max-rss-mb={}", self.max_rss_mb()));
        out
    }
}
