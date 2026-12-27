//! The catalog: library knowledge as data. One TOML file, one row per fact.
//!
//! ```toml
//! kinds = ["remote", "stored"]              # optional, see below
//!
//! [[source]]
//! callee = "net/http.Request.FormValue"   # exact name, or a prefix ending in *
//! out = "Return(0)"
//! kind = "remote"
//!
//! [[sink]]
//! callee = "database/sql.DB.Exec"
//! arg = 1                                  # position in the call, receiver is 0
//! class = "sql"
//! accepts = ["remote"]
//!
//! [[summary]]
//! callee = "strings.ToUpper"
//! from = "Arg(0)"                          # Arg(n), ArgOut(n), Return(j), then a path
//! to = "Return(0)"
//! flow = "value"                           # or "taint", or "same": the object itself and never a copy of it,
//!                                          # or "copy": a new object with the same values
//!
//! [[neutral]]
//! callee = "strings.Len"
//!
//! [[barrier]]
//! callee = "html.EscapeString"
//! out = "Return(0)"
//! clears = ["remote"]
//!
//! [[guard]]
//! callee = "validator.Validate"
//! arg = 0
//! outcome = "nil"                          # true | false | nil | not_nil | returned (the call did not panic)
//! clears = ["remote"]
//!
//! [[like]]                                 # a call of an unknown function with these types
//! takes = "*net/http.Request"              # the type of one parameter
//! gives = "*net/http.Response"             # the type of the first result
//! callee = "(*net/http.Client).Do"         # has the rows of this function
//! arg = 1                                  # the position of the `takes` argument in these rows
//! except = ["*).RoundTrip"]                # optional: not for these functions
//! ```
//!
//! A `[[like]]` row is for a call without a known target: no target has code,
//! or a sink, summary, neutral or source row. An interface of the program with
//! `Do(*http.Request) (*http.Response, error)` is the usual case. The sinks,
//! summaries and barriers of `callee` count when they name no other argument
//! than `arg`; the argument has its own place in the call.
//!
//! A path is a list of contents separated by dots: a field name, `[]` for an
//! element, `{}` for a map value, `["key"]` for a map value under a constant
//! key, `{key}` for a map key, `^` for a dereference, `?` for any content.
//! `{"key"}` is a named part of a modeled value: no key of the program reaches
//! it.
//!
//! In the path of a summary place, `{Arg(i)}` is a map value under the key
//! that argument `i` of the call holds (positions as in `Arg(n)`: the receiver
//! is 0). At a call site it becomes the map value under a key when the
//! argument is a constant, a global variable, or a value whose only origin is
//! one of these through copies; the same constant text or the same global
//! gives the same key in each package. For any other argument it becomes `{}`,
//! the value under any key. A row `to = "Return(0).{Arg(1)}"` is
//! `context.WithValue`: the value is stored under the key of the call.
//! `{Header(Arg(i))}` is the same for a function that writes the key as the
//! name of an HTTP header, `{Lower(Arg(i))}` for small letters (see `keys`).
//!
//! `kinds` tells apart where data comes from. It is optional: without it there
//! is one kind for all data. A source without `kind`/`kinds` gives every kind,
//! and a sink without `accepts` (in the row and in its class) takes every kind.
//! A key that the format does not have is an error.
//!
//! A file can have a top-level `layer = N` (default 0). When a file of a higher
//! layer has a summary or neutral row for a callee, the summary and neutral rows
//! of lower layers for the same callee (the same name, a method written with
//! or without the star of its receiver) are not used. Sources, sinks, barriers
//! and guards are not affected. The order of the files does not matter.
//!
//! A file can have a top-level `every_version = true`. Its rows name the
//! functions of a module without a major version (`example.com/a/b.F`), and they
//! count for each major version (`example.com/a/v2/b.F`) that no row names. Such
//! a file has only classes and rows with a `callee`: source, sink, summary,
//! neutral, barrier, guard and prints rows.

use crate::algebra::{Content, KindSet, Labels, Path};
use crate::frontend_rows;
use crate::ir::Program;
use crate::keys::{KeyText, KeyTexts};
use crate::like::Like;
use crate::probe::{tally, tally_of, Tally};
use crate::proto::{Outcome, TypeClass};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    layer: u32,
    #[serde(default)]
    every_version: bool,
    #[serde(default)]
    kinds: Vec<String>,
    #[serde(default)]
    class: Vec<RawClass>,
    #[serde(default)]
    source: Vec<RawSource>,
    #[serde(default)]
    sink: Vec<RawSink>,
    #[serde(default)]
    summary: Vec<RawSummary>,
    #[serde(default)]
    neutral: Vec<RawNeutral>,
    #[serde(default)]
    barrier: Vec<RawBarrier>,
    #[serde(default)]
    guard: Vec<RawGuard>,
    #[serde(default)]
    prints: Vec<Prints>,
    #[serde(default)]
    shape_rule: Vec<RawShapeRule>,
    #[serde(default)]
    never: Vec<RawNever>,
    #[serde(default)]
    field_label: Vec<RawFieldLabel>,
    #[serde(default)]
    profile: Vec<RawProfile>,
    #[serde(default)]
    like: Vec<Like>,
    /// These rows are for the frontend.
    #[serde(default)]
    entry: Vec<frontend_rows::Entry>,
    #[serde(default)]
    is: Vec<frontend_rows::Is>,
    #[serde(default)]
    parameter: Vec<frontend_rows::Parameter>,
    #[serde(default)]
    message: Vec<frontend_rows::Message>,
    #[serde(default)]
    client: Vec<frontend_rows::Client>,
    #[serde(default)]
    answer: Vec<frontend_rows::Answer>,
    #[serde(default)]
    mount: Vec<frontend_rows::Mount>,
}

impl Raw {
    /// Gives each row the `every_version` of its file.
    fn mark_versions(&mut self) -> Result<(), String> {
        if !self.every_version {
            return Ok(());
        }
        let source_fields = self.source.iter().any(|r| r.field.is_some());
        let sink_fields = self.sink.iter().any(|r| r.field.is_some());
        let of_one_version = [
            ("[[source]] row with `field`", source_fields),
            ("[[sink]] row with `field`", sink_fields),
            ("[[shape_rule]] row", !self.shape_rule.is_empty()),
            ("[[never]] row", !self.never.is_empty()),
            ("[[field_label]] row", !self.field_label.is_empty()),
            ("[[like]] row", !self.like.is_empty()),
        ];
        if let Some((row, _)) = of_one_version.iter().find(|(_, some)| *some) {
            return Err(format!(
                "every_version does not work for a {row}: put it into another file"
            ));
        }
        self.source.iter_mut().for_each(|r| r.every_version = true);
        self.sink.iter_mut().for_each(|r| r.every_version = true);
        self.summary.iter_mut().for_each(|r| r.every_version = true);
        self.neutral.iter_mut().for_each(|r| r.every_version = true);
        self.barrier.iter_mut().for_each(|r| r.every_version = true);
        self.guard.iter_mut().for_each(|r| r.every_version = true);
        self.prints.iter_mut().for_each(|r| r.every_version = true);
        Ok(())
    }
}

/// The kind of all data when no file declares `kinds`.
pub const ONE_KIND: &str = "data";

/// A profile: a view over the findings. The tool keeps every finding; a
/// profile names what a report keeps. `keep_typed` names the sink classes
/// whose marked findings the profile keeps besides the passing ones.
/// `drop_widened_only` also drops the findings whose every route uses a
/// widened fact (a limit cut a path); the default profile does not use it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    name: String,
    #[serde(default)]
    keep_typed: Vec<String>,
    #[serde(default)]
    drop_widened_only: bool,
    /// Keep the findings of this tier and below: `max_tier = 1` is the
    /// `proved` view — the findings whose route carries no guess.
    #[serde(default)]
    max_tier: Option<u8>,
}

/// A label-only field row: at a matching LOAD the loaded value gets the
/// label effect. No kind is added — the row is not a source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFieldLabel {
    field: String,
    /// A position name (`start`, `query`, ...) or a type label, the same
    /// names as a summary row's `label`.
    label: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSource {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    /// A source call: the callee and the place of its result.
    callee: Option<String>,
    out: Option<String>,
    /// An entry point: the transport kind of the endpoint fact, and the part
    /// of each parameter that carries outside data (default: the whole
    /// parameter). For a field row, `path` is the part of the loaded value.
    endpoint: Option<String>,
    #[serde(default)]
    path: String,
    kind: Option<String>,
    #[serde(default)]
    kinds: Vec<String>,
    /// The URL position labels the source's value starts with (see
    /// `[[class]]` and `position_by_name`): `position = ["query", "fragment"]`
    /// for a source that names the whole page URL. Default: `start` (the
    /// value can be the whole URL).
    #[serde(default)]
    position: Vec<String>,
    /// The call gives data of a request (a message of a queue, the headers of
    /// the request), so a run that follows only requests keeps the row.
    #[serde(default)]
    request: bool,
    /// The method gives what its object holds: no source when the function made
    /// the object itself, as for `field`.
    #[serde(default)]
    getter: bool,
    /// A field (property) source: a LOAD step of this property, declared on
    /// this type (`<Type>#<prop>`), is a source. A row has `field` or
    /// `callee`/`endpoint`, never both.
    #[serde(default)]
    field: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSink {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    #[serde(default)]
    callee: String,
    #[serde(default)]
    arg: u32,
    #[serde(default)]
    path: String,
    /// The full type names of the program whose call sites take the
    /// `path` split: at a site whose argument type names none of them
    /// (or has no type fact) the argument is read whole. The converter
    /// writes the list from the curated sqlizer types it saw at the
    /// argument's sites (mixed call sites). Empty: the path applies at
    /// every site, as before.
    #[serde(default)]
    path_types: Vec<String>,
    /// A method of the sink argument's own type that renders it (`via`),
    /// and the result of that method that is read (`via_result`): at a
    /// site where the concrete type of the argument is known, is not in
    /// `path_types`, and has this method with a body, the sink reads that
    /// result of the method called on the argument, and not the argument
    /// itself. A query object with its own `ToSql`: only the text that the
    /// method returns is query text. At every other site the argument is
    /// read as the rest of the row says.
    #[serde(default)]
    via: Option<String>,
    #[serde(default)]
    via_result: u32,
    class: String,
    #[serde(default)]
    accepts: Vec<String>,
    /// The type classes that make no finding of this class at the sink
    /// argument: a sanitizer the reader of the catalog sees. The names are
    /// the Flow IR type classes (`number`, `bool`, ...), the full type
    /// strings of the program (`github.com/google/uuid.UUID`), or label
    /// names a summary row puts on the value (`digest`).
    #[serde(default)]
    barrier_types: Vec<String>,
    /// The argument is an end only when it is a text itself. A query function
    /// can take a text or an object with the values to look for: it binds
    /// these values, so they cannot change the statement. An argument whose
    /// type is not known counts.
    #[serde(default)]
    text_only: bool,
    /// A field (property) sink: a STORE step of this property, declared on
    /// this type (`<Type>#<prop>`), is a sink. A row has `field` or
    /// `callee`, never both.
    #[serde(default)]
    field: Option<String>,
}

/// A sink class, declared once: the barrier types and the default kinds of
/// every sink row of the class. A sink row's own `barrier_types` join the
/// class list (union); a row's own `accepts` replaces the class default.
/// A named profile (a view over the findings): the marked findings of
/// `keep_typed` join the passing ones. `default` and `all` are built in.
#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    pub keep_typed: Vec<String>,
    pub drop_widened_only: bool,
    /// Keep the findings of this tier and below (None: no bound).
    pub max_tier: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClass {
    name: String,
    /// Take every sink row of this class as the class's own sink rows (the
    /// same callee, arg and path), with the class's OWN barrier types,
    /// default kinds and required positions. The row stays written once,
    /// under the class it names. One level only: a target that itself has
    /// `sinks_of` is a load error, and so is a target no class entry
    /// declares and no sink row uses.
    #[serde(default)]
    sinks_of: Option<String>,
    #[serde(default)]
    barrier_types: Vec<String>,
    #[serde(default)]
    accepts: Vec<String>,
    /// The URL position labels a value must be able to carry for the class
    /// to fire (`requires_position = ["start"]` for open_redirect): a value
    /// that carries none of them is cut and counted.
    #[serde(default)]
    requires_position: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSummary {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    callee: String,
    from: String,
    to: String,
    flow: String,
    /// The label the row puts on the value it moves: a URL position
    /// (`query`, `fragment`, `after-safe-prefix`, `start`) or a barrier
    /// label (`digest` — the digest flows but sanitizes the injection
    /// classes). No label: the value keeps what it has.
    #[serde(default)]
    label: Option<String>,
    /// The row comes from the table of another service, and that service needed a guess for it. The row then
    /// carries the guess of a remote result, so a finding that uses it does not look certain.
    /// In a row about a function value: the callee can call it, but the program does not say with which data
    /// (a rule engine that reads the call from a text). The row then carries the guess of such a call.
    /// In a row that writes into an argument: the callee does it only sometimes (`errors.As` gives the
    /// error only when it has the asked type). The row then carries the guess of such a write.
    #[serde(default)]
    guessed: bool,
    /// For a row on an interface method: an implementation with known code counts with its own code, and the row is
    /// only for the others. Without this, the row counts for each implementation.
    #[serde(default)]
    own_code_first: bool,
    /// The type marks that the value got in the other service (`number`, `digest`, ...), when no way there
    /// is without a mark.
    #[serde(default)]
    types: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNeutral {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    callee: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBarrier {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    callee: String,
    out: String,
    clears: Vec<String>,
}

/// A function that prints its arguments, or all sinks of a class: the text
/// that it makes of a value comes from the value's own method, when its type
/// has one (see `prints.rs`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prints {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    pub every_version: bool,
    pub callee: Option<String>,
    pub class: Option<String>,
    /// The argument with the format text. A call whose format is not a
    /// constant, or asks for the fields of the values (`%#v`), prints all.
    pub format: Option<u32>,
    /// The methods that the printer looks for: `Error() string`. The number of
    /// the parameters and the results must be the same. `Error`: each method of
    /// this name.
    #[serde(default)]
    pub with: Vec<String>,
    /// The wire names of the fields that it does not print.
    #[serde(default)]
    pub skips: Vec<String>,
    /// It looks for the methods of the values in the fields too.
    #[serde(default)]
    pub deep: bool,
    /// It looks for the method of a value in at most so many lists or maps and prints the values below them as they
    /// are: 0 for an argument, 1 for the arguments of `...any`. Without this, in all of them.
    pub lists: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGuard {
    /// The row counts for every major version of its module.
    #[serde(skip)]
    every_version: bool,
    callee: String,
    arg: u32,
    outcome: String,
    #[serde(default)]
    clears: Vec<String>,
    /// The value label the guard puts on the checked content: the value at
    /// the guarded argument (or at each checked field path) carries this
    /// label to every sink, where the class barrier lists decide whether a
    /// finding is shown. A mark, not a delete. Empty: the row keeps the
    /// legacy behaviour — it removes kinds (`clears`).
    #[serde(default)]
    label: String,
    /// The argument positions whose values name the checked fields of the
    /// argument: at a call, each of these arguments holds (a value derived
    /// from) a pointer to a field of the argument, and the content at that
    /// field's path below the argument is what the check covers. The row
    /// then gives no kinds to the argument itself; guard_rows exports one
    /// summary guard per field path it can read out of the call's flow.
    /// Empty: the guard covers the argument itself.
    #[serde(default)]
    field_args: Vec<u32>,
    /// The constructor that builds one element of a `field_args` value: at a
    /// call of this callee, the argument at position `field_arg` of the
    /// constructor names the field its result checks (for a validator whose
    /// rule values are built by `Field(&x.F, ...)`, the `Field` callee).
    /// Empty: the walk resolves a call result only through summary rows.
    #[serde(default)]
    field_ctor: String,
    /// The argument positions of the rules that check the argument itself,
    /// for a validator that gets the value and its rules: the value then has
    /// the labels of the rules (`[[shape_rule]]`).
    #[serde(default)]
    rule_args: Vec<u32>,
    /// The label is for each value in the list or the map that the argument
    /// holds, not for the argument itself.
    #[serde(default)]
    each: bool,
    /// The argument positions that must hold constants only, for example the
    /// list of the allowed words. For another call the row says nothing.
    #[serde(default)]
    constants: Vec<u32>,
}

/// A place in a call: argument `n`, the argument object after the call, or
/// result `j`, with a path below it.
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum Slot {
    Arg(u32),
    ArgOut(u32),
    Return(u32),
    /// Parameter `.1` of the function value in argument `.0`: the callee
    /// calls the value with this data. Only in a summary row.
    CallParam(u32, u32),
    /// Result `.1` of the function value in argument `.0`, as the callee gets
    /// it. A row with this place says that the callee calls the value. Only
    /// in a summary row.
    CallReturn(u32, u32),
}

#[derive(Clone, Debug)]
pub struct Place {
    pub slot: Slot,
    /// Where the function value of `CallParam` and `CallReturn` sits in the
    /// argument. Empty: the argument is the function value.
    pub func: Path,
    /// Items of `func` that are a map value under the key of a call argument.
    pub func_keyed: Vec<Keyed>,
    pub path: Path,
    /// Items of `path` that are a map value under the key of a call
    /// argument. The item in `path` is `{}`; the call site replaces it.
    pub keyed: Vec<Keyed>,
}

/// An item of a path that is a map value under the key of a call argument.
#[derive(Copy, Clone, Debug)]
pub struct Keyed {
    /// The index in the path.
    pub item: usize,
    /// The position of the argument.
    pub arg: u32,
    /// How the function uses the text of the argument.
    pub text: KeyText,
}

#[derive(Clone, Debug)]
pub struct Source {
    /// The callee pattern of a source call; empty for an endpoint rule.
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    /// The transport kind of an endpoint rule.
    pub endpoint: Option<String>,
    pub out: Place,
    pub kinds: KindSet,
    /// The URL position labels the source's value starts with (a bitset of
    /// `POS_*`; 0 = the default `start`).
    pub position: u8,
    /// The value is data of a request: an endpoint, or a call that says so.
    pub is_request: bool,
    /// The method gives what its object holds, see `Overwrites::holds_own`.
    pub getter: bool,
    /// The property of a field (property) source: a LOAD step of this
    /// field, declared on this type, is a source. `None` for a call or
    /// endpoint rule.
    pub field: Option<FieldTarget>,
}

/// The property a field row names: `<Type>#<prop>`.
#[derive(Clone, Debug)]
pub struct FieldTarget {
    /// The row's text, as the finding and the checker report it.
    pub spec: String,
    /// The property name (after the `#`).
    pub prop: String,
    /// The declaring type, interned in the program's type table (normed,
    /// like the loader remaps `decl_types`).
    pub type_id: u32,
}

/// A label-only field row: at a matching LOAD the loaded value gets
/// `labels` (a position name REPLACES the position set, a type label adds
/// a simple label). No kind is added.
#[derive(Clone, Debug)]
pub struct FieldLabel {
    pub target: FieldTarget,
    pub labels: Labels,
}

impl Source {
    /// A name for reports: the callee pattern, `endpoint <kind>`, or the
    /// `<Type>#<prop>` of a field (property) row.
    pub fn label(&self) -> String {
        if let Some(f) = &self.field {
            return f.spec.clone();
        }
        match &self.endpoint {
            Some(k) => format!("endpoint {k}"),
            None => self.callee.clone(),
        }
    }
    /// Is this a rule about calls? An endpoint rule and a field row are not.
    pub fn names_calls(&self) -> bool {
        self.endpoint.is_none() && self.field.is_none()
    }
}

/// One entry of a sink class's barrier list: a Flow IR type class
/// (`number`, `bool`, ...), or a named thing — the full type string of the
/// program (`github.com/google/uuid.UUID`) or a label a summary row puts on
/// the value (`digest`).
#[derive(Clone, Eq, PartialEq, Debug)]
pub enum BarrierName {
    Class(TypeClass),
    Named(String),
}

impl BarrierName {
    /// The name as the label machine writes it (`simple:<name>`).
    pub fn label_name(&self) -> String {
        match self {
            BarrierName::Class(c) => type_class_name(*c).to_string(),
            BarrierName::Named(s) => s.clone(),
        }
    }
}

/// The proto name of a type class, without the `TYPE_` prefix.
pub fn type_class_name(c: TypeClass) -> &'static str {
    match c {
        TypeClass::TypeOpaque => "opaque",
        TypeClass::TypeString => "string",
        TypeClass::TypeBytes => "bytes",
        TypeClass::TypeNumber => "number",
        TypeClass::TypeBool => "bool",
        TypeClass::TypeError => "error",
        TypeClass::TypeContext => "context",
        TypeClass::TypeStruct => "struct",
        TypeClass::TypeCollection => "collection",
        TypeClass::TypeMap => "map",
        TypeClass::TypePointer => "pointer",
        TypeClass::TypeStructPointer => "struct_pointer",
        TypeClass::TypeFunction => "function",
        TypeClass::TypeInterface => "interface",
    }
}

#[derive(Clone, Debug)]
pub struct Sink {
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    pub arg: u32,
    pub path: Path,
    /// The type names that gate the `path` split (see `RawSink`): the
    /// split read applies at a site whose argument node's static type is
    /// in this list; every other site reads the argument whole. Empty:
    /// the path applies everywhere.
    pub path_types: Vec<String>,
    /// The method of the argument's type that renders it, and the result
    /// read (see `RawSink`). `None`: the argument is read itself.
    pub via: Option<String>,
    pub via_result: u32,
    pub class: String,
    pub accepts: KindSet,
    /// The barrier names that make no finding of this class (see
    /// `RawSink`): the row's own list joined with its class's.
    pub barrier: Vec<BarrierName>,
    /// Only an argument that is a text itself is an end (see `RawSink`).
    pub text_only: bool,
    /// The property of a field (property) sink: a STORE step of this
    /// field, declared on this type, is a sink. `None` for a call rule.
    pub field: Option<FieldTarget>,
    /// The classes that fire this row: `(class, kinds)`, the row's own
    /// class first, then every `sinks_of` class with its kinds (the row's
    /// own `accepts` when it names some, else that class's defaults). The
    /// solve carries the row once; the per-class cut (barrier list,
    /// required positions) happens when findings are written.
    pub family: Vec<(String, KindSet)>,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    pub from: Place,
    pub to: Place,
    pub keeps_value: bool,
    /// The two places hold one object: a writer around another writer. A write
    /// through one is a write through the other.
    pub same: bool,
    /// The function makes a new object with the same values, also behind its
    /// pointers. A write into one of the two objects does not change the other.
    pub copy: bool,
    pub layer: u32,
    /// The label the row puts on the value it moves (see `RawSummary`).
    pub labels: Labels,
    /// The row rests on a guess (see `RawSummary`).
    pub guessed: bool,
    /// Known code counts before this row (see `RawSummary`).
    pub own_code_first: bool,
}

#[derive(Clone, Debug)]
pub struct Neutral {
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    pub layer: u32,
}

/// Rows of a lower layer that a higher layer replaced for one callee.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Replaced {
    pub callee: String,
    pub summary_rows: usize,
    pub neutral_rows: usize,
}

#[derive(Clone, Debug)]
pub struct Barrier {
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    pub out: Place,
    pub clears: KindSet,
}

#[derive(Clone, Debug)]
pub struct Guard {
    pub callee: String,
    /// The row counts for every major version of its module.
    pub every_version: bool,
    pub arg: u32,
    pub outcome: Outcome,
    pub clears: KindSet,
    /// The value label of the row (`label` above), as a label effect;
    /// `ty_clear` set and the name in `ty_add`. None (`ty_clear` false and
    /// no name) when the row has no label and keeps the legacy behaviour.
    pub marks: Labels,
    /// The argument positions that name the checked fields of the argument
    /// (see `RawGuard`); empty: the guard covers the argument itself.
    pub field_args: Vec<u32>,
    /// The constructor that builds one element of a `field_args` value
    /// (see `RawGuard`); empty: none.
    pub field_ctor: String,
    /// The argument positions of the rules that check the argument itself
    /// (see `RawGuard`).
    pub rule_args: Vec<u32>,
    /// The label is for each value in the argument (see `RawGuard`).
    pub each: bool,
    /// The arguments that must hold constants only.
    pub constants: Vec<u32>,
}

/// A shaping-rule row: a rule value (a global, or the result of a call)
/// that gives the field it checks a value label. Read by the walk that
/// resolves the checked field paths of a guard row with `field_args`: at a
/// call of the row's `field_ctor`, the rules in the call's arguments name
/// the labels of the field.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawShapeRule {
    /// The symbol of the rule value: the global (`.../is.UUID`) or the
    /// callee (`.../In`).
    value: String,
    /// True: the rule is the result of a call of `value`. False: the rule
    /// is a load of the global `value`.
    #[serde(default)]
    call: bool,
    /// The value label the rule puts on the field.
    #[serde(default)]
    label: String,
    /// The rule is made from the rules in the arguments of the call, and it
    /// passes a value only when all of them pass it.
    #[serde(default)]
    through: bool,
    /// The rule has the label only when each argument of the call is a
    /// constant: `In("a", "b")`.
    #[serde(default)]
    constants: bool,
    /// The validator does not look at the rules after this one, for some values
    /// or for all: `Skip`.
    #[serde(default)]
    ends: bool,
}

/// A call that never ends with an outcome, for a function without a body:
/// `errors.New` never gives nil.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNever {
    callee: String,
    outcome: String,
    /// Only when this argument is a constant, and not one of these:
    /// `status.Error(codes.OK, text)` gives nil.
    arg: Option<u32>,
    #[serde(default)]
    unless: Vec<String>,
}

fn outcome_named(name: &str) -> Result<Outcome, String> {
    Ok(match name {
        // the call came back: `uuid.MustParse` panics for a bad value
        "returned" => Outcome::Unspecified,
        "true" => Outcome::True,
        "false" => Outcome::False,
        "nil" => Outcome::Nil,
        "not_nil" => Outcome::NotNil,
        other => return Err(format!("unknown outcome {other}")),
    })
}

#[derive(Clone, Debug)]
pub struct ShapeRule {
    pub value: String,
    pub call: bool,
    pub marks: Labels,
    pub through: bool,
    pub constants: bool,
    pub ends: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub kinds: Vec<String>,
    pub profiles: Vec<Profile>,
    pub sources: Vec<Source>,
    pub sinks: Vec<Sink>,
    pub summaries: Vec<Summary>,
    pub neutrals: Vec<Neutral>,
    pub barriers: Vec<Barrier>,
    pub guards: Vec<Guard>,
    /// The rows for unknown functions with the types of a known one.
    pub likes: Vec<Like>,
    pub prints: Vec<Prints>,
    /// The shaping-rule rows (see `RawShapeRule`).
    pub shape_rules: Vec<ShapeRule>,
    /// The outcomes that a function never has (see `RawNever`).
    never: BTreeMap<(String, i32), Vec<(Option<u32>, Vec<String>)>>,
    /// The rows of lower layers that were dropped, per callee.
    pub replaced: Vec<Replaced>,
    /// The distinct sink class names, in the order of their first occurrence
    /// among the sinks. `SinkClass(i)` names `classes[i]`.
    pub classes: Vec<String>,
    /// The type barrier of each sink class, parallel to `classes`: the union
    /// of the `barrier_types` of the sinks that declare the class and of the
    /// class's own `[[class]]` entry.
    pub class_barriers: Vec<Vec<BarrierName>>,
    /// The default kinds of each sink class, parallel to `classes`: the
    /// `accepts` of the class's `[[class]]` entry (0 when none).
    pub class_default_accepts: Vec<KindSet>,
    /// The URL position labels each sink class requires, parallel to
    /// `classes`: a value that carries none of them is cut and counted.
    pub class_requires_position: Vec<u8>,
    /// Every barrier name of every class, as the label machine writes it:
    /// the class names and the named entries. A node whose class or type is
    /// in this set puts the label on the value that sits at it.
    pub barrier_names: std::collections::BTreeSet<String>,
    /// Barrier names that are neither a known type class nor a type string
    /// of the loaded program (a label name like `digest`, or a type absent
    /// from a package). Not an error; reported in the stats.
    pub barrier_types_unseen: u64,
    /// The rules by their normalised callee name, built once when the
    /// catalog is ready. Every match of a rule by a callee name goes through
    /// it; a lookup gives the same rules in the same order as the scan of
    /// the rule list, so the run does not change.
    index: CalleeIndex,
    /// The field (property) rows by their property name, built once when
    /// the catalog is ready: one lookup per LOAD/STORE step. The rule
    /// indexes are the positions in `sources` / `sinks`.
    pub field_sources: std::collections::BTreeMap<String, Vec<u32>>,
    pub field_sinks: std::collections::BTreeMap<String, Vec<u32>>,
    /// The label-only field rows, by their property name: one lookup per
    /// LOAD step. The indexes are the positions in `field_labels`.
    pub field_labels: Vec<FieldLabel>,
    pub field_labels_index: std::collections::BTreeMap<String, Vec<u32>>,
    /// Some summary row names a parameter or the result of a function value
    /// (`Arg(n).Parameter(k)`, `Arg(n).ReturnValue`): the catalog says which
    /// callees call their function values. Only then does a call of a
    /// function value inside a modelled callee follow such a row; without
    /// these rows the run is the one of a catalog without the form.
    pub call_slots: bool,
    /// The constants under which the functions of the summary rows know a key.
    pub key_texts: KeyTexts,
}

/// The rule kinds that the callee index serves. The index of one kind holds
/// the rules of the matching rule list.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum RuleKind {
    Source,
    Sink,
    Summary,
    Neutral,
    Barrier,
    Guard,
    Prints,
}

/// The parts of the typed default that a callee without a body gets, per
/// `Catalog::default_parts`.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum DefaultParts {
    /// No row names the callee: the inputs reach the results, and the call
    /// writes into the receiver or a pointer argument.
    Full,
    /// Only source or sink rows name the callee: the inputs reach the
    /// results, but the row says what the call consumes or makes, not that
    /// it changes its arguments — no write into the receiver or a pointer
    /// argument.
    ResultOnly,
    /// A summary (a propagation row) or a neutral row names the callee:
    /// the rows replace the typed default.
    None,
}

/// Rules by the name of their function: a whole name, or a name with a `*` at
/// the end, for all functions whose name begins like this.
#[derive(Clone, Debug, Default)]
struct Names {
    /// Normalised name -> ascending rule indexes.
    exact: BTreeMap<String, Vec<u32>>,
    /// The normalised name without its `*`, with the rule index; ascending by
    /// rule index.
    prefix: Vec<(String, u32)>,
}

impl Names {
    /// The rules come with ascending indexes.
    fn add(&mut self, name: String, rule: u32) {
        match name.strip_suffix('*') {
            Some(prefix) => self.prefix.push((prefix.to_string(), rule)),
            None => self.exact.entry(name).or_default().push(rule),
        }
    }

    /// Calls `f` for each rule that names `name`, ascending by rule index: the
    /// order of a scan over the rule list. Did a rule name it?
    fn lookup<F: FnMut(u32)>(&self, name: &str, f: &mut F) -> bool {
        let mut hit = false;
        let exact = self.exact.get(name).map_or(&[][..], Vec::as_slice);
        let mut next = 0;
        for (p, i) in &self.prefix {
            while next < exact.len() && exact[next] < *i {
                f(exact[next]);
                hit = true;
                next += 1;
            }
            if norm_starts_with(name, p) {
                f(*i);
                hit = true;
            }
        }
        for &i in &exact[next..] {
            f(i);
            hit = true;
        }
        hit
    }

    fn any(&self, name: &str) -> bool {
        self.exact.contains_key(name) || self.prefix.iter().any(|(p, _)| norm_starts_with(name, p))
    }

    fn is_empty(&self) -> bool {
        self.exact.is_empty() && self.prefix.is_empty()
    }
}

/// The rules of one kind, by the normalised callee name.
#[derive(Clone, Debug, Default)]
struct RuleIndex {
    names: Names,
    /// Every rule, by its name without the `[...]` type-argument lists: the
    /// generic instance `(*pkg.T[int]).Build[int]` finds the row
    /// `(pkg.T).Build` here. Tried only when the exact name has no row.
    generic: BTreeMap<String, Vec<u32>>,
    /// The rules that count for every major version of a module, by the name
    /// without a version. Tried only when the name of the version has no row.
    every_version: Names,
    /// The functions that a row describes for one version, by the name without
    /// a version. The summary and neutral rows of a function belong together, so
    /// for these functions no rule for every version says what they move.
    described: Names,
}

/// The names without a version of the functions that a summary or neutral row
/// describes for one version.
fn described_versions(cat: &Catalog) -> Names {
    let rows = (cat.summaries.iter().map(|r| (&r.callee, r.every_version)))
        .chain(cat.neutrals.iter().map(|r| (&r.callee, r.every_version)));
    let mut names = Names::default();
    for (callee, every_version) in rows {
        if !every_version {
            if let Some(name) = without_major_version(&plain_name(callee)) {
                names.add(name, 0);
            }
        }
    }
    names
}

/// The name of a function of a later major version (`example.com/a/v2/b.F`)
/// without its version (`example.com/a/b.F`).
fn without_major_version(name: &str) -> Option<String> {
    name.match_indices("/v").find_map(|(at, _)| {
        let rest = &name[at + 2..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let after = &rest[digits..];
        let version: u32 = rest[..digits].parse().ok()?;
        (version >= 2 && after.starts_with(['/', '.'])).then(|| format!("{}{after}", &name[..at]))
    })
}

impl RuleIndex {
    /// `rules`: the number of each rule, the name of its function, and whether
    /// it counts for every major version.
    fn build<'r>(rules: impl Iterator<Item = (usize, &'r str, bool)>) -> RuleIndex {
        let mut ix = RuleIndex::default();
        for (i, callee, every_version) in rules {
            let i = i as u32;
            let norm = without_receiver_star(callee).into_owned();
            // a row for the stream of one method says nothing about another one
            if without_method(&norm) != norm {
                ix.names.add(norm, i);
                continue;
            }
            let stripped = unbracketed(&norm).into_owned();
            if every_version {
                ix.every_version.add(stripped.clone(), i);
            }
            ix.generic.entry(stripped).or_default().push(i);
            ix.names.add(norm, i);
        }
        ix
    }
}

/// How many catalog lookups of this thread matched through the generic
/// (stripped) name so far.
pub fn generic_hits() -> u64 {
    tally_of(Tally::GenericHits)
}

impl RuleIndex {
    /// The rules that name `name`, ascending by rule index. When the exact
    /// name has no row and the name carries type arguments, the name without
    /// them is tried, and then the rows that count for every major version.
    fn lookup<F: FnMut(u32)>(&self, name: &str, f: &mut F) {
        let norm = without_receiver_star(name);
        if self.names.lookup(norm.as_ref(), f) {
            if let Some(function) = function_of_request(&norm) {
                self.lookup(function, f);
            }
            return;
        }
        let of_every_method = without_method(&norm);
        if of_every_method != norm {
            return self.lookup(of_every_method, f);
        }
        // no row on the exact name: the stripped (generic) form
        let short = unbracketed(norm.as_ref());
        let mut out: Vec<u32> = Vec::new();
        if short != norm {
            if let Some(v) = self.names.exact.get(short.as_ref()) {
                out.extend_from_slice(v);
            }
            if let Some(v) = self.generic.get(short.as_ref()) {
                out.extend_from_slice(v);
            }
            if !out.is_empty() {
                out.sort_unstable();
                out.dedup();
                tally(Tally::GenericHits, 1);
            }
        }
        if out.is_empty() {
            if let Some(name) = self.without_version(&short) {
                self.every_version.lookup(&name, &mut |i| out.push(i));
            }
        }
        for i in out {
            f(i);
        }
    }

    fn any(&self, name: &str) -> bool {
        let norm = without_receiver_star(name);
        if self.names.any(norm.as_ref()) {
            return true;
        }
        let of_every_method = without_method(&norm);
        if of_every_method != norm {
            return self.any(of_every_method);
        }
        let short = unbracketed(norm.as_ref());
        if short != norm && self.generic.contains_key(short.as_ref()) {
            tally(Tally::GenericHits, 1);
            return true;
        }
        self.without_version(&short)
            .is_some_and(|name| self.every_version.any(&name))
    }

    /// The name of a function of a later major version, as a row for every
    /// version has it. `None`: no such row can count for this function.
    fn without_version(&self, name: &str) -> Option<String> {
        if self.every_version.is_empty() {
            return None;
        }
        without_major_version(name).filter(|name| !self.described.any(name))
    }
}

/// The callee index: one rule list per kind of rule.
#[derive(Clone, Debug, Default)]
struct CalleeIndex {
    source: RuleIndex,
    sink: RuleIndex,
    summary: RuleIndex,
    neutral: RuleIndex,
    barrier: RuleIndex,
    guard: RuleIndex,
    prints: RuleIndex,
}

/// The name of a method without the star of its receiver: `(*pkg.T).M` and
/// `(pkg.T).M` are one name. A function name stays as it is.
fn without_receiver_star(name: &str) -> std::borrow::Cow<'_, str> {
    match name.strip_prefix("(*") {
        Some(rest) => std::borrow::Cow::Owned(format!("({rest}")),
        None => std::borrow::Cow::Borrowed(name),
    }
}

/// The name of a call that sends a message to another service, without the contract (see `load::callee_name`).
fn without_method(name: &str) -> &str {
    crate::contract::split(name).0
}

/// The function of a call that sends a request of HTTP, GraphQL or Kafka. The rows for one contract come on top of the
/// rows for the function: these say what the library does, and the others where the request goes.
fn function_of_request(name: &str) -> Option<&str> {
    let (function, contract) = crate::contract::split(name);
    contract.and_then(crate::contract::kind).map(|_| function)
}

/// The name without its `[...]` type-argument lists (balanced brackets):
/// `(*pkg.T[int]).Build[int]` and `(*pkg.T).Build` are one method. The
/// brackets are matched by a scan; the count nests, and an unclosed `[`
/// strips the rest of the name.
fn unbracketed(name: &str) -> std::borrow::Cow<'_, str> {
    if !name.contains('[') {
        return std::borrow::Cow::Borrowed(name);
    }
    let bytes: Vec<u8> = unstarred(name).collect();
    std::borrow::Cow::Owned(String::from_utf8_lossy(&bytes).into_owned())
}

/// How many times this thread called `pattern_matches` so far. The two counts
/// name the cost of the catalog match: a run that tests every row for every
/// call site shows it here. Per function the solver reads the deltas.
pub fn pattern_tests() -> u64 {
    tally_of(Tally::PatternTests)
}

/// How many of these calls matched.
pub fn pattern_hits() -> u64 {
    tally_of(Tally::PatternHits)
}

/// Does the pattern name this callee? Exact, or a prefix that ends in `*`.
/// A method name matches with or without the star of its receiver: the
/// receiver kind (pointer or value) is not part of the identity of a method
/// in a library model. A pattern without the method of another service also
/// names the calls that send a message to one.
pub fn pattern_matches(pattern: &str, name: &str) -> bool {
    tally(Tally::PatternTests, 1);
    let ok = match pattern.strip_suffix('*') {
        Some(prefix) => norm_starts_with(name, prefix),
        None => norm_eq(pattern, name) || norm_eq(pattern, without_method(name)),
    };
    if ok {
        tally(Tally::PatternHits, 1);
    }
    ok
}

/// The bytes of `s` with the star of a pointer receiver removed: in
/// `(*pkg.T).M` the `*` after `(` is not part of the identity of the method.
/// Every balanced `[...]` type-argument list is dropped the same way: the
/// generic instance `(*pkg.T[int]).Build[int]` is the same method as the
/// row `(*pkg.T).Build`. The iterator allocates nothing; `pattern_matches`
/// runs in the inner loop of the catalog match.
fn unstarred(s: &str) -> impl Iterator<Item = u8> + Clone + '_ {
    #[derive(Clone)]
    struct Norm<'a> {
        it: std::str::Bytes<'a>,
        star: Option<usize>,
        i: usize,
        depth: u32,
    }
    impl Iterator for Norm<'_> {
        type Item = u8;
        fn next(&mut self) -> Option<u8> {
            loop {
                let b = self.it.next()?;
                match b {
                    _ if Some(self.i) == self.star => {}
                    b'[' => self.depth += 1,
                    b']' => self.depth = self.depth.saturating_sub(1),
                    _ if self.depth == 0 => {
                        self.i += 1;
                        return Some(b);
                    }
                    _ => {}
                }
                self.i += 1;
            }
        }
    }
    let star = if s.as_bytes().first() == Some(&b'(') && s.as_bytes().get(1) == Some(&b'*') {
        Some(1usize)
    } else {
        None
    };
    Norm {
        it: s.bytes(),
        star,
        i: 0,
        depth: 0,
    }
}

/// A name as the rules of the catalog see it: without the receiver star and
/// without lists of type arguments.
pub(crate) fn plain_name(name: &str) -> String {
    String::from_utf8_lossy(&unstarred(name).collect::<Vec<u8>>()).into_owned()
}

/// Are the two names equal without their receiver star?
fn norm_eq(a: &str, b: &str) -> bool {
    unstarred(a).eq(unstarred(b))
}

/// Does `name` begin with `head`, when both sides are read without their
/// receiver star?
fn norm_starts_with(name: &str, head: &str) -> bool {
    let mut n = unstarred(name);
    let mut h = unstarred(head);
    loop {
        match (n.next(), h.next()) {
            (_, None) => return true,
            (Some(x), Some(y)) if x == y => continue,
            _ => return false,
        }
    }
}

impl Catalog {
    pub fn empty() -> Catalog {
        Catalog::default()
    }

    /// Parse a catalog. Field names and map keys are resolved against the
    /// program, so the program is complete before the catalog is read.
    pub fn parse(text: &str, prog: &mut Program) -> Result<Catalog, String> {
        Catalog::parse_many(&[text], prog)
    }

    /// Parse several catalog files as one catalog. The kinds are declared in
    /// one file at most, or equal in each file that declares them; the rows
    /// of all files are joined.
    pub fn parse_many(texts: &[&str], prog: &mut Program) -> Result<Catalog, String> {
        let mut raw = Raw::default();
        let mut summaries: Vec<(u32, RawSummary)> = Vec::new();
        let mut neutrals: Vec<(u32, RawNeutral)> = Vec::new();
        for (i, text) in texts.iter().enumerate() {
            let of_file = |e: &dyn std::fmt::Display| format!("catalog file {}: {e}", i + 1);
            let mut part: Raw = toml::from_str(text).map_err(|e| of_file(&e))?;
            part.mark_versions().map_err(|e| of_file(&e))?;
            let for_frontend = frontend_rows::Rows {
                entry: std::mem::take(&mut part.entry),
                is: std::mem::take(&mut part.is),
                parameter: std::mem::take(&mut part.parameter),
                message: std::mem::take(&mut part.message),
                client: std::mem::take(&mut part.client),
                answer: std::mem::take(&mut part.answer),
                mount: std::mem::take(&mut part.mount),
            };
            for_frontend.check().map_err(|e| of_file(&e))?;
            if !part.kinds.is_empty() {
                if raw.kinds.is_empty() {
                    raw.kinds = part.kinds.clone();
                } else if raw.kinds != part.kinds {
                    return Err(format!(
                        "catalog file {} declares other kinds than an earlier file",
                        i + 1
                    ));
                }
            }
            raw.class.extend(part.class);
            raw.source.extend(part.source);
            raw.sink.extend(part.sink);
            summaries.extend(part.summary.into_iter().map(|r| (part.layer, r)));
            neutrals.extend(part.neutral.into_iter().map(|r| (part.layer, r)));
            raw.barrier.extend(part.barrier);
            raw.guard.extend(part.guard);
            raw.prints.extend(part.prints);
            raw.shape_rule.extend(part.shape_rule);
            raw.never.extend(part.never);
            raw.field_label.extend(part.field_label);
            raw.profile.extend(part.profile);
            raw.like.extend(part.like);
        }
        // most rule files do not tell kinds apart: then there is one kind for all data
        if raw.kinds.is_empty() && !(raw.source.is_empty() && raw.sink.is_empty()) {
            raw.kinds.push(ONE_KIND.to_string());
        }
        let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
        for (i, k) in raw.kinds.iter().enumerate() {
            kinds.insert(k.clone(), i as u32);
        }
        if raw.kinds.len() > 32 {
            return Err("more than 32 kinds".into());
        }
        let mask = |names: &[String]| -> Result<KindSet, String> {
            let mut m = 0;
            for n in names {
                let i = kinds.get(n).ok_or_else(|| format!("unknown kind {n}"))?;
                m |= 1 << i;
            }
            Ok(m)
        };
        let mut c = Catalog {
            kinds: raw.kinds.clone(),
            ..Default::default()
        };
        let every = c.all_kinds();
        // The highest layer that models each callee decides; lower rows for it go.
        let mut top: BTreeMap<String, u32> = BTreeMap::new();
        for (layer, r) in summaries
            .iter()
            .map(|(l, r)| (*l, &r.callee))
            .chain(neutrals.iter().map(|(l, r)| (*l, &r.callee)))
        {
            let e = top
                .entry(without_receiver_star(r).into_owned())
                .or_insert(layer);
            *e = (*e).max(layer);
        }
        let mut replaced: BTreeMap<String, Replaced> = BTreeMap::new();
        let mut note = |callee: &str, summary: bool| {
            let e = replaced
                .entry(without_receiver_star(callee).into_owned())
                .or_insert_with(|| Replaced {
                    callee: callee.to_string(),
                    summary_rows: 0,
                    neutral_rows: 0,
                });
            if summary {
                e.summary_rows += 1;
            } else {
                e.neutral_rows += 1;
            }
        };
        let beaten = |layer: u32, callee: &str| {
            top.get(without_receiver_star(callee).as_ref())
                .is_some_and(|t| *t > layer)
        };
        summaries.retain(|(l, r)| {
            let drop = beaten(*l, &r.callee);
            if drop {
                note(&r.callee, true);
            }
            !drop
        });
        neutrals.retain(|(l, r)| {
            let drop = beaten(*l, &r.callee);
            if drop {
                note(&r.callee, false);
            }
            !drop
        });
        c.replaced = replaced.into_values().collect();
        // the sink classes, declared once: the barrier list, the default
        // kinds and the required positions of every sink row of the class
        let mut class_defaults: BTreeMap<String, (Vec<BarrierName>, KindSet, u8)> = BTreeMap::new();
        for cl in &raw.class {
            let mut barrier = Vec::new();
            for n in &cl.barrier_types {
                barrier.push(parse_barrier_name(n, prog, &mut c.barrier_types_unseen)?);
            }
            let accepts = mask(&cl.accepts)?;
            let mut requires = 0u8;
            for p in &cl.requires_position {
                let Some(b) = crate::algebra::position_by_name(p) else {
                    return Err(format!(
                        "class {} requires an unknown position {p}",
                        cl.name
                    ));
                };
                requires |= b;
            }
            class_defaults.insert(cl.name.clone(), (barrier, accepts, requires));
        }
        for pr in &raw.profile {
            if c.profiles.iter().any(|p| p.name == pr.name) {
                return Err(format!("profile {} is declared twice", pr.name));
            }
            c.profiles.push(Profile {
                name: pr.name.clone(),
                keep_typed: pr.keep_typed.clone(),
                drop_widened_only: pr.drop_widened_only,
                max_tier: pr.max_tier,
            });
        }
        for s in &raw.source {
            let mut names = s.kinds.clone();
            names.extend(s.kind.clone());
            if let Some(f) = &s.field {
                if s.getter {
                    return Err("`getter` is for a row with `callee`".into());
                }
                if s.callee.is_some() || s.endpoint.is_some() || s.out.is_some() {
                    return Err("a source has `field` or `callee`/`endpoint`, one of them".into());
                }
                let kinds = if names.is_empty() {
                    every
                } else {
                    mask(&names)?
                };
                let mut position = 0u8;
                for p in &s.position {
                    let Some(b) = crate::algebra::position_by_name(p) else {
                        return Err(format!("unknown source position {p}"));
                    };
                    position |= b;
                }
                c.sources.push(Source {
                    callee: String::new(),
                    every_version: false,
                    endpoint: None,
                    out: Place {
                        slot: Slot::Return(0),
                        func: Path::EMPTY,
                        func_keyed: Vec::new(),
                        path: parse_path(&s.path, prog)?.with_rest(),
                        keyed: Vec::new(),
                    },
                    kinds,
                    position,
                    is_request: s.request,
                    getter: false,
                    field: Some(parse_field(f, prog)?),
                });
                continue;
            }
            let (callee, endpoint, out) = match (&s.callee, &s.endpoint) {
                (Some(c), None) => {
                    let out = s.out.as_ref().ok_or("a source call needs `out`")?;
                    (c.clone(), None, parse_place(out, prog, false)?)
                }
                (None, Some(k)) => {
                    if s.out.is_some() {
                        return Err("an endpoint source has `path`, not `out`".into());
                    }
                    let place = Place {
                        slot: Slot::Return(0),
                        func: Path::EMPTY,
                        func_keyed: Vec::new(),
                        path: parse_path(&s.path, prog)?,
                        keyed: Vec::new(),
                    };
                    (String::new(), Some(k.clone()), place)
                }
                _ => return Err("a source has `callee` or `endpoint`, one of them".into()),
            };
            if s.getter && !callee.starts_with('(') {
                return Err(format!("`getter` is for a method, and not for {callee:?}"));
            }
            let mut position = 0u8;
            for p in &s.position {
                let Some(b) = crate::algebra::position_by_name(p) else {
                    return Err(format!("unknown source position {p}"));
                };
                position |= b;
            }
            c.sources.push(Source {
                callee,
                every_version: s.every_version,
                endpoint,
                out,
                kinds: if names.is_empty() {
                    every
                } else {
                    mask(&names)?
                },
                position,
                is_request: s.request || s.endpoint.is_some(),
                getter: s.getter,
                field: None,
            });
        }
        // the classes that take another class's sink rows as their own
        let sinks_derived: BTreeMap<String, Vec<String>> = {
            let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for cl in &raw.class {
                if let Some(t) = &cl.sinks_of {
                    m.entry(t.clone()).or_default().push(cl.name.clone());
                }
            }
            m
        };
        for s in &raw.sink {
            if !c.classes.contains(&s.class) {
                c.classes.push(s.class.clone());
            }
            if let Some(_f) = &s.field {
                if !s.callee.is_empty() || s.arg != 0 || !s.path.is_empty() {
                    return Err("a field sink has `field`, not `callee`/`arg`/`path`".into());
                }
            }
            let field = match &s.field {
                Some(f) => Some(parse_field(f, prog)?),
                None => None,
            };
            // a row's own `accepts` replaces the class default; without both
            // the row takes every kind
            let accepts = if !s.accepts.is_empty() {
                mask(&s.accepts)?
            } else {
                match class_defaults.get(&s.class) {
                    Some((_, a, _)) if *a != 0 => *a,
                    _ => every,
                }
            };
            let mut barrier =
                parse_barrier_names(&s.barrier_types, prog, &mut c.barrier_types_unseen)?;
            if let Some((cb, _, _)) = class_defaults.get(&s.class) {
                for b in cb {
                    if !barrier.contains(b) {
                        barrier.push(b.clone());
                    }
                }
            }
            if s.via.is_some() && field.is_some() {
                return Err(format!(
                    "sink row {:?} (class {}): a field sink has no call argument to render (via)",
                    s.field, s.class
                ));
            }
            if s.via.as_deref() == Some("") {
                return Err(format!(
                    "sink row {} (class {}): via is empty",
                    s.callee, s.class
                ));
            }
            c.sinks.push(Sink {
                callee: s.callee.clone(),
                every_version: s.every_version,
                arg: s.arg,
                path: parse_path(&s.path, prog)?,
                path_types: s.path_types.clone(),
                via: s.via.clone(),
                via_result: s.via_result,
                class: s.class.clone(),
                accepts,
                barrier,
                text_only: s.text_only,
                field: field.clone(),
                family: vec![(s.class.clone(), accepts)],
            });
            // the classes that take this row as their own (`sinks_of`):
            // the solve carries the row ONCE, under its own class — no row
            // copy per inheriting class. Each inheriting class joins the
            // row's family with its own kinds (the row's `accepts` when it
            // names some, else the class's defaults) and cuts by its own
            // barrier list when findings are written (offer_hit). The
            // classes sharing sink rows differ only in the barrier, the
            // required positions and the default kinds — all decisions on
            // labels at the sink.
            let row = c.sinks.len() - 1;
            for d in sinks_derived.get(&s.class).into_iter().flatten() {
                if !c.classes.contains(d) {
                    c.classes.push(d.clone());
                }
                if let Some((_, d_accepts, _)) = class_defaults.get(d) {
                    let d_accepts = match (s.accepts.is_empty(), *d_accepts) {
                        (false, _) => accepts,
                        (true, 0) => every,
                        (true, d) => d,
                    };
                    c.sinks[row].family.push((d.clone(), d_accepts));
                }
            }
        }
        // the targets of `sinks_of` must exist: a class the catalog
        // declares, or a class some sink row uses. A target that itself
        // inherits is a chain, and a name no row and no class declares is
        // unknown — both are load errors, never silence.
        for cl in &raw.class {
            if let Some(t) = &cl.sinks_of {
                // the target itself inherits: a chain
                if raw
                    .class
                    .iter()
                    .any(|x| x.name == *t && x.sinks_of.is_some())
                {
                    return Err(format!(
                        "class {} inherits the sinks of class {t}, which itself has sinks_of: a chain of sinks_of is a load error",
                        cl.name
                    ));
                }
                if !class_defaults.contains_key(t) && !c.sinks.iter().any(|s| &s.class == t) {
                    return Err(format!(
                        "class {} inherits the sinks of unknown class {t}",
                        cl.name
                    ));
                }
            }
        }
        for (layer, s) in &summaries {
            let keeps_value = match s.flow.as_str() {
                "value" | "same" | "copy" => true,
                "taint" => false,
                other => {
                    return Err(format!(
                        "summary flow must be value, same, copy or taint, not {other}"
                    ))
                }
            };
            let mut labels = match &s.label {
                None => Labels::none(),
                Some(name) => match crate::algebra::position_by_name(name) {
                    Some(pos) => Labels::position(pos),
                    None => Labels {
                        ty_clear: true,
                        ty_add: [name.clone()].into_iter().collect(),
                        ..Labels::default()
                    },
                },
            };
            labels.ty_clear |= !s.types.is_empty();
            labels.ty_add.extend(s.types.iter().cloned());
            let to = parse_place(&s.to, prog, true)?;
            if matches!(to.slot, Slot::Arg(_)) {
                return Err(format!(
                    "summary {}: `to = \"{}\"` is the argument before the call; a function writes into `ArgOut(n)`",
                    s.callee, s.to
                ));
            }
            c.summaries.push(Summary {
                every_version: s.every_version,
                guessed: s.guessed,
                own_code_first: s.own_code_first,
                callee: s.callee.clone(),
                from: parse_place(&s.from, prog, true)?,
                to,
                keeps_value,
                same: s.flow == "same",
                copy: s.flow == "copy",
                layer: *layer,
                labels,
            });
        }
        let keyed = c
            .summaries
            .iter()
            .flat_map(|s| [&s.from, &s.to])
            .flat_map(|p| p.keyed.iter().chain(&p.func_keyed));
        let forms = keyed.map(|k| k.text).collect();
        c.key_texts = KeyTexts::new(prog, &forms);
        c.neutrals = neutrals
            .iter()
            .map(|(layer, n)| Neutral {
                callee: n.callee.clone(),
                every_version: n.every_version,
                layer: *layer,
            })
            .collect();
        for b in &raw.barrier {
            c.barriers.push(Barrier {
                callee: b.callee.clone(),
                every_version: b.every_version,
                out: parse_place(&b.out, prog, false)?,
                clears: mask(&b.clears)?,
            });
        }
        c.prints = std::mem::take(&mut raw.prints);
        if let Some(p) = c.prints.iter().find(|p| p.deep && p.lists.is_some()) {
            return Err(format!(
                "[[prints]] {}: `lists` is not for a `deep` rule",
                p.callee.as_deref().unwrap_or_default()
            ));
        }
        // a path keeps the number of its rule in one byte; a deep rule has three, and a rule with `lists` has one more
        // for each list
        let numbers = c
            .prints
            .iter()
            .map(|p| 1 + 2 * p.deep as usize + p.lists.unwrap_or(0) as usize)
            .sum::<usize>();
        if numbers > u8::MAX as usize - 1 {
            return Err(format!("too many [[prints]] rules: {}", c.prints.len()));
        }
        for g in &raw.guard {
            let outcome = outcome_named(&g.outcome)?;
            let marks = if g.label.is_empty() {
                Labels::none()
            } else {
                Labels {
                    ty_clear: true,
                    ty_add: [g.label.clone()].into_iter().collect(),
                    ..Labels::default()
                }
            };
            c.guards.push(Guard {
                callee: g.callee.clone(),
                every_version: g.every_version,
                arg: g.arg,
                outcome,
                clears: mask(&g.clears)?,
                marks,
                field_args: g.field_args.clone(),
                field_ctor: g.field_ctor.clone(),
                rule_args: g.rule_args.clone(),
                each: g.each,
                constants: g.constants.clone(),
            });
        }
        // the shaping-rule rows: the same label effect as a guard label
        for r in &raw.shape_rule {
            c.shape_rules.push(ShapeRule {
                value: r.value.clone(),
                call: r.call,
                marks: match r.label.is_empty() {
                    true => Labels::none(),
                    false => Labels {
                        ty_clear: true,
                        ty_add: [r.label.clone()].into_iter().collect(),
                        ..Labels::default()
                    },
                },
                through: r.through,
                constants: r.constants,
                ends: r.ends,
            });
        }
        for n in &raw.never {
            if n.arg.is_none() != n.unless.is_empty() {
                return Err(format!(
                    "never row {}: `arg` and `unless` go together",
                    n.callee
                ));
            }
            let key = (n.callee.clone(), outcome_named(&n.outcome)? as i32);
            c.never
                .entry(key)
                .or_default()
                .push((n.arg, n.unless.clone()));
        }
        // the barrier, the default kinds and the required positions of each
        // class: the sinks' own lists joined with the class's `[[class]]`
        // entry
        c.class_barriers = c.classes.iter().map(|_| Vec::new()).collect();
        c.class_default_accepts = c.classes.iter().map(|_| 0).collect();
        c.class_requires_position = c.classes.iter().map(|_| 0).collect();
        for (name, (barrier, accepts, requires)) in &class_defaults {
            let Some(ci) = c.classes.iter().position(|k| k == name) else {
                continue;
            };
            c.class_default_accepts[ci] = *accepts;
            c.class_requires_position[ci] = *requires;
            for b in barrier {
                if !c.class_barriers[ci].contains(b) {
                    c.class_barriers[ci].push(b.clone());
                }
            }
        }
        for s in &c.sinks {
            let ci = c.class_index(&s.class);
            for t in &s.barrier {
                if !c.class_barriers[ci as usize].contains(t) {
                    c.class_barriers[ci as usize].push(t.clone());
                }
            }
        }
        // every barrier name, as the label machine writes it: a node whose
        // class or type is in the set puts the label on the value at it
        for ci in 0..c.classes.len() {
            for b in &c.class_barriers[ci] {
                c.barrier_names.insert(b.label_name());
            }
        }
        c.likes = raw.like;
        crate::like::copy_rows(prog, &mut c)?;
        // the index: one build per run, all lookups after this are in it.
        // Endpoint sources name no callee, so they stay out of the index,
        // and field rows too (see `Source::names_calls`).
        fn rows<'r, R>(
            rows: &'r [R],
            name: impl Fn(&'r R) -> (&'r String, bool) + 'r,
        ) -> impl Iterator<Item = (usize, &'r str, bool)> {
            (rows.iter().enumerate()).map(move |(i, r)| (i, name(r).0.as_str(), name(r).1))
        }
        let described = described_versions(&c);
        c.index = CalleeIndex {
            source: RuleIndex::build(
                rows(&c.sources, |r| (&r.callee, r.every_version))
                    .filter(|(i, ..)| c.sources[*i].names_calls()),
            ),
            sink: RuleIndex::build(
                rows(&c.sinks, |r| (&r.callee, r.every_version))
                    .filter(|(i, ..)| c.sinks[*i].field.is_none()),
            ),
            summary: RuleIndex {
                described: described.clone(),
                ..RuleIndex::build(rows(&c.summaries, |r| (&r.callee, r.every_version)))
            },
            neutral: RuleIndex {
                described,
                ..RuleIndex::build(rows(&c.neutrals, |r| (&r.callee, r.every_version)))
            },
            barrier: RuleIndex::build(rows(&c.barriers, |r| (&r.callee, r.every_version))),
            prints: RuleIndex::build((c.prints.iter().enumerate()).filter_map(|(i, r)| {
                let callee = r.callee.as_deref()?;
                Some((i, callee, r.every_version))
            })),
            guard: RuleIndex::build(rows(&c.guards, |r| (&r.callee, r.every_version))),
        };
        // the field rows, by property name: one lookup per LOAD/STORE step
        let mut field_sources = std::collections::BTreeMap::new();
        for (i, s) in c.sources.iter().enumerate() {
            if let Some(f) = &s.field {
                field_sources
                    .entry(f.prop.clone())
                    .or_insert_with(Vec::new)
                    .push(i as u32);
            }
        }
        let mut field_sinks = std::collections::BTreeMap::new();
        for (i, s) in c.sinks.iter().enumerate() {
            if let Some(f) = &s.field {
                field_sinks
                    .entry(f.prop.clone())
                    .or_insert_with(Vec::new)
                    .push(i as u32);
            }
        }
        c.field_sources = field_sources;
        c.field_sinks = field_sinks;
        // the label-only field rows: the same match as a field source, the
        // label effect of a summary row
        for l in &raw.field_label {
            let target = parse_field(&l.field, prog)?;
            let labels = match crate::algebra::position_by_name(&l.label) {
                Some(pos) => Labels::position(pos),
                None => Labels {
                    ty_clear: true,
                    ty_add: [l.label.clone()].into_iter().collect(),
                    ..Labels::default()
                },
            };
            let i = c.field_labels.len() as u32;
            c.field_labels_index
                .entry(target.prop.clone())
                .or_default()
                .push(i);
            c.field_labels.push(FieldLabel { target, labels });
        }
        let call_slot = |p: &Place| matches!(p.slot, Slot::CallParam(..) | Slot::CallReturn(..));
        c.call_slots = c
            .summaries
            .iter()
            .any(|s| call_slot(&s.from) || call_slot(&s.to));
        Ok(c)
    }

    fn kind_index(&self, kind: RuleKind) -> &RuleIndex {
        match kind {
            RuleKind::Source => &self.index.source,
            RuleKind::Sink => &self.index.sink,
            RuleKind::Summary => &self.index.summary,
            RuleKind::Neutral => &self.index.neutral,
            RuleKind::Barrier => &self.index.barrier,
            RuleKind::Guard => &self.index.guard,
            RuleKind::Prints => &self.index.prints,
        }
    }

    /// The rules of one kind whose pattern names `name`, ascending by rule
    /// index — the order of the scan over the rule list.
    pub fn rule_named(&self, kind: RuleKind, name: &str) -> Vec<u32> {
        let mut out = Vec::new();
        self.kind_index(kind).lookup(name, &mut |i| out.push(i));
        out
    }

    /// Keeps only the sink classes of the list, or, when each name has a `-`
    /// in front, all classes but these. A sink row without a class still says
    /// that its callee is known, but no value is followed to it: a run for
    /// each class finds what one run for all classes finds, with less memory.
    pub fn keep_classes(&mut self, list: &str) -> Result<(), String> {
        let names: Vec<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .collect();
        let without = names.iter().filter(|n| n.starts_with('-')).count();
        if names.is_empty() || without > 0 && without < names.len() {
            return Err(
                "--classes: a list of sink classes, all of them with a `-` in front or none".into(),
            );
        }
        let names: Vec<&str> = names.iter().map(|n| n.trim_start_matches('-')).collect();
        if let Some(n) = names.iter().find(|n| !self.classes.iter().any(|c| c == *n)) {
            return Err(format!("--classes: no sink row has the class {n}"));
        }
        for s in &mut self.sinks {
            s.family
                .retain(|(class, _)| names.contains(&class.as_str()) == (without == 0));
        }
        Ok(())
    }

    /// Follows only the data of requests: a source row of a call or a field
    /// still says that its callee is known, but it gives no value. In a large
    /// program most values come from such calls.
    pub fn keep_requests(&mut self) {
        self.sources
            .iter_mut()
            .filter(|s| !s.is_request)
            .for_each(|s| s.kinds = 0);
        for rows in self.field_sources.values_mut() {
            rows.retain(|&i| self.sources[i as usize].is_request);
        }
    }

    /// The sink rows for a callee that the run looks for.
    pub fn sinks_named(&self, names: &[String]) -> Vec<u32> {
        let mut rows = self.rules_named(RuleKind::Sink, names);
        rows.retain(|&i| !self.sinks[i as usize].family.is_empty());
        rows
    }

    /// The rules of one kind whose pattern names one of `names`; a rule that
    /// several names share comes once, and the indexes ascend.
    pub fn rules_named(&self, kind: RuleKind, names: &[String]) -> Vec<u32> {
        let mut out = Vec::new();
        let ix = self.kind_index(kind);
        for n in names {
            ix.lookup(n, &mut |i| out.push(i));
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Can a rule for `callee` be the rule for a call of `name`?
    /// `every_version`: the rule counts for every major version.
    pub fn is_rule_for(&self, callee: &str, every_version: bool, name: &str) -> bool {
        pattern_matches(callee, name)
            || (every_version
                && without_major_version(&plain_name(name))
                    .is_some_and(|name| pattern_matches(callee, &name)))
    }

    /// Does a rule of one kind name `name`?
    pub fn any_named(&self, kind: RuleKind, name: &str) -> bool {
        self.kind_index(kind).any(name)
    }

    /// Does a call of this function never end with the outcome? `constant`: the
    /// text of an argument that is a constant.
    pub fn never<'a>(
        &self,
        name: &str,
        outcome: i32,
        constant: impl Fn(u32) -> Option<&'a str>,
    ) -> bool {
        if self.never.is_empty() {
            return false;
        }
        let holds = |(arg, unless): &(Option<u32>, Vec<String>)| match arg {
            None => true,
            Some(a) => constant(*a).is_some_and(|text| !unless.iter().any(|u| u == text)),
        };
        self.never
            .get(&(name.to_string(), outcome))
            .is_some_and(|rows| rows.iter().any(holds))
    }

    /// Does the catalog have a summary, neutral, source or sink row for this
    /// callee? Such a callee is "modeled": it gets no typed default.
    pub fn models(&self, name: &str) -> bool {
        self.any_named(RuleKind::Summary, name)
            || self.any_named(RuleKind::Neutral, name)
            || self.any_named(RuleKind::Source, name)
            || self.any_named(RuleKind::Sink, name)
    }

    /// The types that a rule names: a value of such a type gets a mark, or a
    /// sink reads a part of it.
    pub fn named_types(&self) -> std::collections::BTreeSet<String> {
        let read = self.sinks.iter().flat_map(|s| &s.path_types);
        self.barrier_names.iter().chain(read).cloned().collect()
    }

    /// The rows on this interface method are only for implementations without known code: they are summary rows, and all
    /// of them say `own_code_first`.
    pub fn own_code_first(&self, name: &str) -> bool {
        let (mut some, mut all) = (false, true);
        self.index.summary.lookup(name, &mut |i| {
            some = true;
            all &= self.summaries[i as usize].own_code_first;
        });
        let other = [RuleKind::Neutral, RuleKind::Source, RuleKind::Sink];
        some && all && !other.iter().any(|kind| self.any_named(*kind, name))
    }

    /// Does any row of the catalog (of any kind) name this callee? A row on
    /// the concrete method wins over a row on an interface method that the
    /// method implements.
    pub fn names_callee(&self, name: &str) -> bool {
        self.models(name)
            || self.any_named(RuleKind::Barrier, name)
            || self.any_named(RuleKind::Guard, name)
    }

    /// Does a summary or neutral row of a layer above 0 model this callee?
    pub fn models_above_base(&self, name: &str) -> bool {
        let mut hit = false;
        self.index.summary.lookup(name, &mut |i| {
            hit = hit || self.summaries[i as usize].layer > 0
        });
        if !hit {
            self.index.neutral.lookup(name, &mut |i| {
                hit = hit || self.neutrals[i as usize].layer > 0
            });
        }
        hit
    }

    /// Which parts of the typed default apply to a callee without a body,
    /// named by any of `names` (the concrete name and the interface names).
    /// ONE rule for the solver and the route checker: the solver gives the
    /// parts, the checker accepts the same parts.
    pub fn default_parts(&self, names: &[String]) -> DefaultParts {
        for n in names {
            if self.any_named(RuleKind::Summary, n) || self.any_named(RuleKind::Neutral, n) {
                return DefaultParts::None;
            }
        }
        for n in names {
            if self.any_named(RuleKind::Source, n) || self.any_named(RuleKind::Sink, n) {
                return DefaultParts::ResultOnly;
            }
        }
        DefaultParts::Full
    }

    pub fn kind_mask(&self, name: &str) -> KindSet {
        match self.kinds.iter().position(|k| k == name) {
            Some(i) => 1 << i,
            None => panic!("catalog has no kind {name}"),
        }
    }

    /// The type barrier of the sink class `ci`.
    pub fn class_barrier(&self, ci: u32) -> &[BarrierName] {
        self.class_barriers
            .get(ci as usize)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// The index of a sink class name in `classes`.
    pub fn class_index(&self, name: &str) -> u32 {
        self.classes
            .iter()
            .position(|c| c == name)
            .unwrap_or_else(|| panic!("catalog has no sink class {name}")) as u32
    }

    pub fn all_kinds(&self) -> KindSet {
        if self.kinds.is_empty() {
            1
        } else if self.kinds.len() >= 32 {
            u32::MAX
        } else {
            (1u32 << self.kinds.len()) - 1
        }
    }
}

/// A Flow IR type class by its name (`number`, `bool`, ... as the proto enum
/// names them without the `TYPE_` prefix).
fn parse_type_class(name: &str) -> Result<TypeClass, String> {
    let c = match name {
        "opaque" => TypeClass::TypeOpaque,
        "string" => TypeClass::TypeString,
        "bytes" => TypeClass::TypeBytes,
        "number" => TypeClass::TypeNumber,
        "bool" => TypeClass::TypeBool,
        "error" => TypeClass::TypeError,
        "context" => TypeClass::TypeContext,
        "struct" => TypeClass::TypeStruct,
        "collection" => TypeClass::TypeCollection,
        "map" => TypeClass::TypeMap,
        "function" => TypeClass::TypeFunction,
        "interface" => TypeClass::TypeInterface,
        "pointer" => TypeClass::TypePointer,
        "struct_pointer" => TypeClass::TypeStructPointer,
        other => return Err(format!("unknown type class {other}")),
    };
    Ok(c)
}

/// One barrier list entry: a known type class name, or a named entry (a
/// full type string of the program, or a label name like `digest`). A name
/// that is neither is not an error (the type may be absent from a package);
/// it is counted in `unseen`.
fn parse_barrier_name(name: &str, prog: &Program, unseen: &mut u64) -> Result<BarrierName, String> {
    match parse_type_class(name) {
        Ok(c) => Ok(BarrierName::Class(c)),
        Err(_) => {
            // A known label name (`digest`, the text-free mark, the
            // format-verb mark, the closed-set mark) is a
            // deliberate barrier entry, not a type the program missed: it
            // is never counted as unseen.
            if name != "digest"
                && name != "text_free"
                && name != "content_free"
                && name != "closed_set"
                && !prog.types.iter().any(|t| t == name)
            {
                *unseen += 1;
            }
            Ok(BarrierName::Named(name.to_string()))
        }
    }
}

fn parse_barrier_names(
    names: &[String],
    prog: &Program,
    unseen: &mut u64,
) -> Result<Vec<BarrierName>, String> {
    names
        .iter()
        .map(|n| parse_barrier_name(n, prog, unseen))
        .collect()
}

fn parse_path(text: &str, prog: &mut Program) -> Result<Path, String> {
    let (p, keyed) = parse_keyed_path(&split_path(text), prog)?;
    if !keyed.is_empty() {
        return Err(format!("path {text}: `{{Arg(i)}}` is only for a summary"));
    }
    Ok(p)
}

/// A field row's `field = "<Type>#<prop>"`: the declaring type, interned
/// in the program's type table (normed like the loader remaps
/// `decl_types`), and the property name.
fn parse_field(spec: &str, prog: &mut Program) -> Result<FieldTarget, String> {
    let Some((ty, prop)) = spec.split_once('#') else {
        return Err(format!("field {spec}: the form is `<Type>#<prop>`"));
    };
    if ty.is_empty() || prop.is_empty() || spec.contains('*') {
        return Err(format!("field {spec}: a bare type and a property name"));
    }
    let type_id = prog.type_id(ty.trim_start_matches('*'));
    Ok(FieldTarget {
        spec: spec.to_string(),
        prop: prop.to_string(),
        type_id,
    })
}

/// A path, and the items of it that are keyed by a call argument.
fn parse_keyed_path(parts: &[String], prog: &mut Program) -> Result<(Path, Vec<Keyed>), String> {
    let mut items = Vec::new();
    let mut keyed = Vec::new();
    for part in parts {
        let key = part
            .strip_prefix('{')
            .and_then(|p| p.strip_suffix('}'))
            .map(KeyText::parse);
        let c = match part.as_str() {
            p if key.is_some_and(|(_, a)| a.starts_with("Arg(")) => {
                let (text, arg) = key.unwrap_or_default();
                let arg = arg[4..].strip_suffix(')').and_then(|n| n.parse().ok());
                let arg = arg.ok_or_else(|| format!("bad keyed content {p}"))?;
                keyed.push(Keyed {
                    item: items.len(),
                    arg,
                    text,
                });
                Content::map_value()
            }
            "[]" => Content::element(),
            "{}" => Content::map_value(),
            "{key}" => Content::map_key(),
            "^" => Content::deref(),
            "?" => Content::unknown(),
            p if p.starts_with("{\"") && p.ends_with("\"}") => {
                // a named part of a modeled value (the text and the bound
                // args of a SQL builder, say): its own content kind — no Go
                // map key can address it, so a map value under an unknown
                // key must not match it
                Content::part(prog.constant(&p[2..p.len() - 2]))
            }
            p if constant_key(p).is_some() => {
                Content::map_value_at(prog.constant(constant_key(p).unwrap_or_default()))
            }
            p if p.starts_with('[') => {
                return Err(format!("{p} is no key: write [1] or [\"name\"]"))
            }
            p => {
                let spec = p
                    .strip_prefix('<')
                    .and_then(|q| q.strip_suffix('>'))
                    .unwrap_or(p);
                prog.resolve_field(spec)?
            }
        };
        items.push(c);
    }
    if crate::algebra::fitting(&items) < items.len() {
        return Err(format!("path {} is too long", parts.join(".")));
    }
    Ok((Path::of(&items), keyed))
}

/// `["name"]`: the value under this key. `[1]`: the second element of a list,
/// in a language where a function gives lists like `[key, value]`.
fn constant_key(part: &str) -> Option<&str> {
    let key = part.strip_prefix('[')?.strip_suffix(']')?;
    if let Some(text) = key.strip_prefix('"').and_then(|k| k.strip_suffix('"')) {
        return (!text.is_empty()).then_some(text);
    }
    (!key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())).then_some(key)
}

fn split_path(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_braces = false;
    for ch in text.chars() {
        match ch {
            '{' | '<' | '[' => {
                in_braces = true;
                cur.push(ch);
            }
            '}' | '>' | ']' => {
                in_braces = false;
                cur.push(ch);
            }
            '.' if !in_braces => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_place(text: &str, prog: &mut Program, keyed_ok: bool) -> Result<Place, String> {
    let (head, rest) = match text.find(')') {
        Some(i) => (&text[..=i], text[i + 1..].trim_start_matches('.')),
        None => return Err(format!("bad place {text}")),
    };
    let num = |prefix: &str| -> Option<u32> {
        head.strip_prefix(prefix)?.strip_suffix(')')?.parse().ok()
    };
    let parts = split_path(rest);
    let call = parts.iter().position(|p| {
        p == "ReturnValue" || p.starts_with("ReturnValue(") || p.starts_with("Parameter(")
    });
    let (mut func, mut path) = (&[][..], &parts[..]);
    let slot = if let Some(n) = num("ArgOut(") {
        Slot::ArgOut(n)
    } else if let Some(n) = num("Arg(") {
        if let Some(i) = call {
            (func, path) = (&parts[..i], &parts[i + 1..]);
            let index = |name: &str| {
                let k = parts[i].strip_prefix(name)?.strip_suffix(')')?;
                Some(k.parse::<u32>().map_err(|_| format!("bad place {text}")))
            };
            match (index("Parameter("), index("ReturnValue(")) {
                (Some(k), _) => Slot::CallParam(n, k?),
                (_, Some(j)) => Slot::CallReturn(n, j?),
                _ if parts[i] == "ReturnValue" => Slot::CallReturn(n, 0),
                _ => return Err(format!("bad place {text}")),
            }
        } else {
            Slot::Arg(n)
        }
    } else if let Some(j) = num("Return(") {
        Slot::Return(j)
    } else {
        return Err(format!("bad place {text}"));
    };
    let (func, func_keyed) = parse_keyed_path(func, prog)?;
    let (path, keyed) = parse_keyed_path(path, prog)?;
    if !(keyed.is_empty() && func_keyed.is_empty()) && !keyed_ok {
        return Err(format!("place {text}: `{{Arg(i)}}` is only for a summary"));
    }
    if matches!(slot, Slot::CallParam(..) | Slot::CallReturn(..)) && !keyed_ok {
        return Err(format!(
            "place {text}: a parameter or the result of a function value is only for a summary"
        ));
    }
    Ok(Place {
        slot,
        func,
        func_keyed,
        path,
        keyed,
    })
}
