//! Puts the routes of two services together at a call: which field of the request goes into which field of the message.
//!
//! A finding of the engine names Go types and rules. A `Row` says the same in the words of the contracts: from a
//! field of the request of this method to a field of the request of that method, or to a place in the code. The rows
//! of two services meet at a contract, because both sides know the field numbers of the message.

use super::address::Open;
use super::contract;
use super::message::{self, Wire};
use super::methods::{Call, Entry, Methods};
use super::results::{Finding, Place};
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

/// The path that means the whole message.
pub const WHOLE: &str = "*";

/// Do services call each other at such a contract? An old result has a key as the contract of an HTTP route.
pub fn is_called(kind: &str, contract: &str) -> bool {
    kind == "grpc" || contract::kind(contract).is_some()
}

/// Where a row begins. A `field` is a path of field numbers (`3.1`), or `WHOLE`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Input {
    /// The request of a method with a contract
    Method {
        kind: String,
        contract: String,
        field: String,
    },
    /// The input of a function without a contract
    Function { function: String, field: String },
    /// A message that the code reads, and that is the request of no method
    Message { ty: String, field: String },
    /// The result of a library function
    Value { rule: String },
}

/// Where a row ends.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Output {
    /// A field of a request to another service
    Call {
        contract: String,
        field: String,
        /// The host of the request says that it goes only to this service
        only: Option<String>,
    },
    /// A place in the code
    Sink {
        class: String,
        place: Place,
        rule: String,
        function: String,
    },
}

/// One finding in the words of the contracts.
#[derive(Clone, Debug)]
pub struct Row {
    pub input: Input,
    /// The function that gets the request of `input`. Two types of a service can have the same method. Empty: `input`
    /// is no request of a method with a contract
    pub handler: String,
    pub output: Output,
    pub service: String,
    /// An index into the findings of the service
    pub finding: usize,
    pub tier: u8,
    pub guesses: BTreeSet<String>,
    /// The value has no mark of a check, and it is at the place that the rule asks for
    pub shown: bool,
}

/// Service, input and handler of a row.
type Start<'r> = (&'r str, &'r Input, &'r str);

impl Row {
    fn start(&self) -> Start<'_> {
        (&self.service, &self.input, &self.handler)
    }

    /// Each step is proved.
    pub fn sure(&self) -> bool {
        self.tier == 1 && self.shown
    }
}

/// The names behind the keys and the field numbers of the rows.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// Key of a contract -> its name `<package>.<Service>/<Method>`
    contracts: HashMap<String, String>,
    /// (contract, function or type) -> path of field numbers -> path of field names
    fields: HashMap<String, HashMap<String, String>>,
}

impl Names {
    pub fn contract(&self, key: &str) -> Option<&str> {
        self.contracts.get(key).map(String::as_str)
    }

    /// The field names of a path. `None`: the path is the whole message, or it is not known.
    pub fn field(&self, owner: &str, wire: &str) -> Option<&str> {
        self.fields
            .get(owner)?
            .get(wire)
            .map(String::as_str)
            .filter(|name| !name.is_empty())
    }

    /// The field where a row begins, in words. `None`: the whole input.
    pub fn input(&self, input: &Input) -> Option<&str> {
        match input {
            Input::Method {
                contract: owner,
                field,
                ..
            }
            | Input::Function {
                function: owner,
                field,
            }
            | Input::Message { ty: owner, field } => self.field(owner, field),
            Input::Value { .. } => None,
        }
    }

    /// Adds the names of another service. The names that are here already stay.
    pub fn add(&mut self, other: Names) {
        for (key, name) in other.contracts {
            self.contracts.entry(key).or_insert(name);
        }
        for (owner, fields) in other.fields {
            let known = self.fields.entry(owner).or_default();
            for (wire, name) in fields {
                known.entry(wire).or_insert(name);
            }
        }
    }

    /// The first name of a path stays: all findings of a contract give the same names.
    fn add_field(&mut self, owner: &str, wire: &str, name: &str) {
        let of_owner = match self.fields.get_mut(owner) {
            Some(of_owner) => of_owner,
            None => self.fields.entry(owner.to_string()).or_default(),
        };
        if !of_owner.contains_key(wire) {
            of_owner.insert(wire.to_string(), name.to_string());
        }
    }
}

/// A field on the way into a message: (type, name of the field).
pub type Field = (String, String);

/// The fields on an access path of the engine (`f<type>%23<field>.[].f...`). Steps through slices are no fields.
pub fn fields_on(path: &str) -> Vec<Field> {
    path.split('.')
        .filter_map(|step| step.strip_prefix('f').filter(|rest| !rest.is_empty()))
        .map(|step| {
            let name = decode(step).replace('#', ".");
            match name.rsplit_once('.') {
                Some((ty, field)) => (ty.to_string(), field.to_string()),
                None => (String::new(), name),
            }
        })
        .collect()
}

/// Decodes `%2E` and the like. A `%` without two hexadecimal digits stays.
pub(super) fn decode(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let digit = |i: usize| tail.get(i).and_then(|b| (*b as char).to_digit(16));
        if let (b'%', Some(high), Some(low)) = (first, digit(0), digit(1)) {
            out.push((high * 16 + low) as u8);
            rest = &tail[2..];
        } else {
            out.push(first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path of field numbers and the path of field names of some fields. The path ends at the first field that is no
/// field of a message.
pub fn wires(m: &Methods, fields: &[Field]) -> (String, String) {
    let (mut numbers, mut names) = (Vec::<String>::new(), Vec::new());
    for (ty, field) in fields {
        match m.fields.get(ty).and_then(|of_type| of_type.get(field)) {
            // the group of a oneof has no number: the field inside of it has one
            Some(number) if number.is_empty() => {}
            Some(number) => {
                numbers.push(number_of(number, field));
                names.push(field.as_str());
            }
            None => break,
        }
    }
    let wire = if numbers.is_empty() {
        WHOLE.to_string()
    } else {
        numbers.join(".")
    };
    (wire, names.join("."))
}

/// The number of a field. A field without a number has its JSON name (`json:id`); one that also has no JSON name
/// has the name of the field, so that two such fields are not the same.
fn number_of(number: &str, field: &str) -> String {
    match number {
        "json:" | "json:-" => format!("json:{field}"),
        _ => number.to_string(),
    }
}

/// Is `inner` the same path as `outer`, or a path inside of it?
pub fn under(inner: &str, outer: &str) -> bool {
    outer == WHOLE
        || inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// How the first field of a path belongs to the request of a method.
#[derive(Clone)]
enum Parent {
    /// These fields lead from the request to it
    Way(Vec<Field>),
    /// It is a field of a type with the same fields. Go converts a struct only into such a type
    Twin(String),
    /// It is not clear which field of the request holds it
    Unknown,
    /// The request cannot hold it: the route took a wrong case of a type switch
    Impossible,
}

/// The longest way from a request to a message inside of it.
const MOST_PARENTS: usize = 6;

/// Finds the way from the request of a method to a message inside of it, and remembers the answers.
struct Parents<'m> {
    methods: &'m Methods,
    known: HashMap<(Vec<String>, String), Parent>,
}

impl<'m> Parents<'m> {
    fn new(methods: &'m Methods) -> Self {
        Parents {
            methods,
            known: HashMap::new(),
        }
    }

    /// The path of a source from the request of its method on. `requests`: the types of the parameters.
    /// `None`: no such path exists.
    fn complete(&mut self, requests: &[String], fields: Vec<Field>) -> Option<Vec<Field>> {
        let Some((first, _)) = fields.first() else {
            return Some(fields);
        };
        if requests.is_empty() {
            return Some(fields);
        }
        let question = (requests.to_vec(), first.clone());
        let parent = match self.known.get(&question) {
            Some(parent) => parent.clone(),
            None => {
                let parent = self.find(requests, first);
                self.known.insert(question, parent.clone());
                parent
            }
        };
        match parent {
            Parent::Way(mut way) => {
                way.extend(fields);
                Some(way)
            }
            Parent::Twin(ty) => {
                let mut fields = fields;
                fields[0].0 = ty;
                Some(fields)
            }
            Parent::Unknown => Some(Vec::new()),
            Parent::Impossible => None,
        }
    }

    fn find(&self, requests: &[String], wanted: &str) -> Parent {
        let types = &self.methods.types;
        // the wrapper type of a oneof case is a part of its message
        let holds = |ty: &str| ty == wanted || is_case_of(wanted, ty);
        if requests.iter().any(|r| holds(r)) {
            return Parent::Way(Vec::new());
        }
        if let Some(own) = types.get(wanted).filter(|fields| !fields.is_empty()) {
            if let Some(twin) = requests.iter().find(|r| types.get(*r) == Some(own)) {
                return Parent::Twin(twin.clone());
            }
        }
        let mut seen: HashSet<&str> = requests.iter().map(String::as_str).collect();
        let mut layer: Vec<(&str, Vec<Field>)> =
            requests.iter().map(|r| (r.as_str(), Vec::new())).collect();
        let mut found: Vec<Vec<Field>> = Vec::new();
        let mut all_types_known = true;
        while !layer.is_empty() && found.is_empty() {
            let mut next = Vec::new();
            for (ty, way) in &layer {
                let parts = self.with_cases(ty);
                all_types_known &= parts.iter().any(|part| types.contains_key(*part));
                for part in parts {
                    for (field, field_type) in types.get(part).into_iter().flatten() {
                        let inner = bare(field_type);
                        let mut longer = way.clone();
                        longer.push((part.to_string(), field.clone()));
                        if holds(inner) {
                            found.push(longer);
                        } else if longer.len() < MOST_PARENTS
                            && !is_scalar(inner)
                            && seen.insert(inner)
                        {
                            next.push((inner, longer));
                        }
                    }
                }
            }
            layer = next;
        }
        match found.len() {
            1 => Parent::Way(found.remove(0)),
            0 if all_types_known => Parent::Impossible,
            _ => Parent::Unknown,
        }
    }

    /// The message and the wrapper types of its oneof cases.
    fn with_cases<'t>(&self, ty: &'t str) -> Vec<&'t str>
    where
        'm: 't,
    {
        let after = (std::ops::Bound::Excluded(ty), std::ops::Bound::Unbounded);
        let below = self
            .methods
            .fields
            .range::<str, _>(after)
            .map(|(t, _)| t.as_str());
        let cases = below
            .take_while(|t| t.starts_with(ty))
            .filter(|t| is_case_of(t, ty));
        std::iter::once(ty).chain(cases).collect()
    }
}

fn is_case_of(case: &str, message: &str) -> bool {
    case.strip_prefix(message)
        .is_some_and(|rest| rest.starts_with('_'))
}

/// The type inside of pointers, slices, arrays and maps.
fn bare(ty: &str) -> &str {
    static AROUND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:\*|\[\]|\[\d+\]|map\[[^\]]*\])+").unwrap());
    AROUND.find(ty).map_or(ty, |m| &ty[m.end()..])
}

fn is_scalar(ty: &str) -> bool {
    static SCALAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(string|bool|byte|error|any|u?int\d*|float\d+|\[\]byte|time\.\w+|interface ?\{.*)$",
        )
        .unwrap()
    });
    SCALAR.is_match(ty)
}

/// Writes the findings of one service as rows, and adds the names of the contracts and fields to `names`.
///
/// One finding can give more than one row: a function can serve two contracts.
pub fn rows_of(service: &str, m: &Methods, findings: &[Finding], names: &mut Names) -> Vec<Row> {
    let mut reader = Reader::new(m);
    let mut rows = Vec::new();
    for (number, finding) in findings.iter().enumerate() {
        let output = output_of(finding, names);
        let shown = finding.plain && finding.position_ok;
        for input in reader.inputs_of(finding, names) {
            let handler = match &input {
                Input::Method { .. } => finding.source_function.clone(),
                _ => String::new(),
            };
            rows.push(Row {
                input,
                handler,
                output: output.clone(),
                service: service.to_string(),
                finding: number,
                tier: finding.tier,
                guesses: finding.guesses.iter().cloned().collect(),
                shown,
            });
        }
    }
    rows
}

/// The class of a sink at a request to another service, as `links` writes it:
/// `rpc|<contract>|<field numbers>|<field names>`. At a contract that is a text: `rpc|<contract>|body.note|body.note`,
/// and one more part when the request goes there only by a guess, for example `|start`, or when the host says the
/// service, for example `|to:orders`.
pub struct Called<'a> {
    pub contract: &'a str,
    pub wire: &'a str,
    pub field: &'a str,
    pub open: Vec<Open>,
    pub only: Option<&'a str>,
}

/// Before the name of the service in the class of a sink.
pub const ONLY: &str = "to:";

impl Called<'_> {
    /// Why it is not sure that the request goes to this contract.
    pub fn guesses(&self) -> Vec<String> {
        self.open
            .iter()
            .map(|open| open.guess(self.contract))
            .collect()
    }
}

/// What a sink class says about the called method. `None`: the sink is no request to another service.
pub fn called(sink_class: &str) -> Option<Called<'_>> {
    let mut parts = sink_class.strip_prefix("rpc|")?.splitn(4, '|');
    let (contract, wire) = (parts.next()?, parts.next()?);
    let field = parts.next().unwrap_or("");
    let words = parts.next().unwrap_or("").split(' ');
    Some(Called {
        contract,
        wire,
        field,
        open: words.clone().filter_map(Open::of).collect(),
        only: words.filter_map(|word| word.strip_prefix(ONLY)).next(),
    })
}

fn output_of(finding: &Finding, names: &mut Names) -> Output {
    if let Some(called) = called(&finding.sink_class) {
        let contract = contract::key(called.contract);
        names.add_field(&contract, called.wire, called.field);
        names
            .contracts
            .insert(contract.clone(), called.contract.to_string());
        return Output::Call {
            contract,
            field: called.wire.to_string(),
            only: called.only.map(str::to_string),
        };
    }
    Output::Sink {
        class: finding.sink_class.clone(),
        place: finding.sink.clone(),
        rule: finding.sink_rule.clone(),
        function: finding.sink_function.clone(),
    }
}

/// Knows the methods of a service, to say where a finding begins.
struct Reader<'m> {
    methods: &'m Methods,
    by_function: HashMap<&'m str, Vec<&'m Entry>>,
    /// The calls that get a message from a topic, by their place in the code
    received: HashMap<(&'m str, u32), &'m Call>,
    parents: Parents<'m>,
}

fn place_of(place: &Place) -> (&str, u32) {
    (&place.file, place.line)
}

impl<'m> Reader<'m> {
    fn new(methods: &'m Methods) -> Self {
        let mut by_function: HashMap<&str, Vec<&Entry>> = HashMap::new();
        for entry in &methods.entries {
            by_function.entry(&entry.func).or_default().push(entry);
        }
        let received = methods.clients.iter().filter(|c| c.received().is_some());
        Reader {
            methods,
            by_function,
            received: received
                .map(|call| ((call.file.as_str(), call.line), call))
                .collect(),
            parents: Parents::new(methods),
        }
    }

    fn inputs_of(&mut self, finding: &Finding, names: &mut Names) -> Vec<Input> {
        static GETTER: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\(\*(.+)\)\.Get(\w+)$").unwrap());
        let (rule, path) = finding
            .source_rule
            .split_once(" @ ")
            .unwrap_or((&finding.source_rule, ""));
        let fields = fields_on(path);
        let entries = self
            .by_function
            .get(finding.source_function.as_str())
            .cloned()
            .unwrap_or_default();
        let mut inputs: Vec<Input> = Vec::new();
        let mut add = |input: Input, owner: &str, wire: &str, name: &str| {
            if !inputs.contains(&input) {
                names.add_field(owner, wire, name);
                inputs.push(input);
            }
        };
        if let Some(getter) = GETTER.captures(rule) {
            let (ty, field) = (&getter[1], &getter[2]);
            let (wire, name) = self.getter_path(ty, field, fields);
            // a getter that a method calls on its own request belongs to this method only
            let own = |e: &&&Entry| {
                e.params
                    .iter()
                    .any(|(_, t)| t.trim_start_matches('*') == ty)
            };
            let mut of_method = entries.iter().filter(own).peekable();
            if of_method.peek().is_none() {
                add(
                    Input::Message {
                        ty: ty.to_string(),
                        field: wire.clone(),
                    },
                    ty,
                    &wire,
                    &name,
                );
            }
            for entry in of_method {
                add(input_of(entry, &wire), owner_of(entry), &wire, &name);
            }
        } else if rule.starts_with("endpoint") {
            for entry in entries {
                if !entry.requests.is_empty() {
                    let kind = rule.strip_prefix("endpoint ");
                    if kind == Some(entry.kind.as_str()) {
                        for wire in self.on_the_wire(entry, path) {
                            let input = input_of(entry, &wire.path);
                            add(input, owner_of(entry), &wire.path, &wire.shown);
                        }
                    }
                    continue;
                }
                let requests: Vec<String> = entry
                    .params
                    .iter()
                    .filter(|(_, t)| !t.is_empty())
                    .map(|(_, t)| t.trim_start_matches('*').to_string())
                    .collect();
                if let Some(path) = self.parents.complete(&requests, fields.clone()) {
                    let (wire, name) = wires(self.methods, &path);
                    add(input_of(entry, &wire), owner_of(entry), &wire, &name);
                }
            }
        } else if let Some(call) = self.received.get(&place_of(&finding.source)).copied() {
            let contract = call.received().unwrap_or("");
            let result = call.responses.first().map_or(0, |part| part.at);
            let steps = message::steps_of(path);
            for wire in message::wires(self.methods, &call.responses, result, &steps) {
                let input = Input::Method {
                    kind: "kafka".into(),
                    contract: contract.to_string(),
                    field: wire.path.clone(),
                };
                add(input, contract, &wire.path, &wire.shown);
            }
        } else {
            inputs.push(Input::Value {
                rule: rule.to_string(),
            });
        }
        inputs
    }

    /// The values of the wire that a finding begins at. `path`: `p<parameter>.<access path>`.
    fn on_the_wire(&self, entry: &Entry, path: &str) -> Vec<Wire> {
        let (param, below) = path.split_once('.').unwrap_or((path, ""));
        // without a parameter the finding is from the whole request
        let param = param.strip_prefix('p').and_then(|n| n.parse().ok());
        let param = param.unwrap_or(u32::MAX);
        message::wires(
            self.methods,
            &entry.requests,
            param,
            &message::steps_of(below),
        )
    }

    /// The path of the value that the getter of the field `field` gives, and the fields that are read from it.
    fn getter_path(&self, ty: &str, field: &str, below: Vec<Field>) -> (String, String) {
        let is_field = self
            .methods
            .fields
            .get(ty)
            .is_some_and(|fields| fields.contains_key(field));
        // the getter of a oneof case: the field is in the wrapper type of the case
        let owner = if is_field {
            ty.to_string()
        } else {
            format!("{ty}_{field}")
        };
        let mut path = vec![(owner, field.to_string())];
        path.extend(below);
        let (wire, name) = wires(self.methods, &path);
        if wire == WHOLE {
            return (field.to_string(), field.to_string());
        }
        (wire, name)
    }
}

fn input_of(entry: &Entry, wire: &str) -> Input {
    if entry.contract.is_empty() {
        Input::Function {
            function: entry.func.clone(),
            field: wire.to_string(),
        }
    } else {
        Input::Method {
            kind: entry.kind.clone(),
            contract: entry.contract.clone(),
            field: wire.to_string(),
        }
    }
}

fn owner_of(entry: &Entry) -> &str {
    if entry.contract.is_empty() {
        &entry.func
    } else {
        &entry.contract
    }
}

/// The best row for each input, output and service, in the order of the first one.
pub fn distinct(rows: Vec<Row>) -> Vec<Row> {
    let quality = |row: &Row| (row.tier, !row.shown, row.guesses.len());
    let mut places: HashMap<(Input, String, Output, String), usize> = HashMap::new();
    let mut best: Vec<Row> = Vec::new();
    for row in rows {
        let (input, handler) = (row.input.clone(), row.handler.clone());
        match places.entry((input, handler, row.output.clone(), row.service.clone())) {
            std::collections::hash_map::Entry::Vacant(free) => {
                free.insert(best.len());
                best.push(row);
            }
            std::collections::hash_map::Entry::Occupied(taken) => {
                let old = &mut best[*taken.get()];
                if quality(&row) < quality(old) {
                    *old = row;
                }
            }
        }
    }
    best
}

/// Finds the rows that go on where another row ends.
///
/// Two rows meet at a contract when one path is inside of the other: the first row writes it, the second one reads it.
/// A row that ends at a whole message says "somewhere in this message". When the same input has another row that ends
/// at a field inside of the message, that row says where. The first one then meets only the readers of the whole
/// message.
pub struct Index {
    /// Contract -> rows that begin at its request
    readers: HashMap<String, Vec<usize>>,
    /// Contract -> rows that end at its request
    writers: HashMap<String, Vec<usize>>,
    /// Rows that end at a message, while another row of the same input ends inside of this message
    wide: HashSet<usize>,
}

impl Index {
    pub fn new(rows: &[Row]) -> Index {
        let mut index = Index {
            readers: HashMap::new(),
            writers: HashMap::new(),
            wide: HashSet::new(),
        };
        let mut messages: HashSet<(Start, &str, &str)> = HashSet::new();
        for (number, row) in rows.iter().enumerate() {
            if let Input::Method { kind, contract, .. } = &row.input {
                if is_called(kind, contract) {
                    index
                        .readers
                        .entry(contract.clone())
                        .or_default()
                        .push(number);
                }
            }
            if let Output::Call {
                contract, field, ..
            } = &row.output
            {
                index
                    .writers
                    .entry(contract.clone())
                    .or_default()
                    .push(number);
                for (end, _) in field.match_indices('.') {
                    messages.insert((row.start(), contract, &field[..end]));
                }
            }
        }
        for (number, row) in rows.iter().enumerate() {
            if let Output::Call {
                contract, field, ..
            } = &row.output
            {
                if messages.contains(&(row.start(), contract.as_str(), field.as_str())) {
                    index.wide.insert(number);
                }
            }
        }
        index
    }

    /// The rows that begin where the row `from` ends.
    pub fn next(&self, rows: &[Row], from: usize) -> Vec<usize> {
        let Output::Call { contract, .. } = &rows[from].output else {
            return Vec::new();
        };
        let readers = self.readers.get(contract).into_iter().flatten().copied();
        readers.filter(|&to| self.meet(rows, from, to)).collect()
    }

    /// The rows that end where the row `to` begins.
    pub fn previous(&self, rows: &[Row], to: usize) -> Vec<usize> {
        let Input::Method { kind, contract, .. } = &rows[to].input else {
            return Vec::new();
        };
        if !is_called(kind, contract) {
            return Vec::new();
        }
        let writers = self.writers.get(contract).into_iter().flatten().copied();
        writers.filter(|&from| self.meet(rows, from, to)).collect()
    }

    fn meet(&self, rows: &[Row], from: usize, to: usize) -> bool {
        match (&rows[from].output, &rows[to].input) {
            (Output::Call { field: written, .. }, Input::Method { field: read, .. }) => {
                under(written, read) || under(read, written) && !self.wide.contains(&from)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(json: &str) -> Methods {
        serde_json::from_str(json).unwrap()
    }

    fn field(ty: &str, name: &str) -> Field {
        (ty.to_string(), name.to_string())
    }

    /// A finding from a field of the request of `function` to a place or to a field of another request.
    fn finding(function: &str, source_rule: &str, sink_class: &str) -> Finding {
        Finding {
            source_rule: source_rule.into(),
            source_function: function.into(),
            source: Place {
                file: "app/api.go".into(),
                line: 10,
            },
            sink_rule: "log.Print".into(),
            sink_class: sink_class.into(),
            sink_function: "acme.com/shop/app.write".into(),
            sink: Place {
                file: "app/log.go".into(),
                line: 20,
            },
            sink_arg: 0,
            tier: 1,
            guesses: Vec::new(),
            plain: true,
            position_ok: true,
            value_types: Vec::new(),
            route: Vec::new(),
        }
    }

    fn rows(service: &str, m: &Methods, findings: &[Finding]) -> Vec<Row> {
        rows_of(service, m, findings, &mut Names::default())
    }

    #[test]
    fn fields_on_an_access_path() {
        let path = "facme%2ecom/pb%2eOrder%23Items.[].facme%2ecom/pb%2eItem%23Name.*";
        assert_eq!(
            fields_on(path),
            [
                field("acme.com/pb.Order", "Items"),
                field("acme.com/pb.Item", "Name")
            ]
        );
        assert_eq!(fields_on(""), []);
        assert_eq!(decode("100%"), "100%");
    }

    #[test]
    fn a_path_ends_at_the_first_field_that_is_no_field_of_a_message() {
        let m = methods(
            r#"{"fields": {
                "a.Order": {"Buyer": "2", "Pay": ""},
                "a.Order_Card": {"Card": "5"},
                "a.Buyer": {"Email": "json:", "Phone": "json:"}}}"#,
        );
        let path = |fields: &[Field]| wires(&m, fields);
        assert_eq!(
            path(&[field("a.Order", "Pay"), field("a.Order_Card", "Card")]),
            ("5".into(), "Card".into())
        );
        assert_eq!(
            path(&[field("a.Order", "Buyer"), field("b.Row", "X")]),
            ("2".into(), "Buyer".into())
        );
        assert_eq!(path(&[field("b.Row", "X")]), (WHOLE.into(), String::new()));
        let of_buyer = |name| path(&[field("a.Buyer", name)]).0;
        assert_ne!(of_buyer("Email"), of_buyer("Phone"));
    }

    #[test]
    fn a_path_is_inside_of_itself_and_of_the_messages_around_it() {
        assert!(under("3.1", "3") && under("3", "3") && under("3", WHOLE));
        assert!(!under("31", "3") && !under("3", "3.1"));
    }

    #[test]
    fn a_nested_message_gets_its_parent_field() {
        let m = methods(
            r#"{"types": {
                "a.Order": {"Buyer": "*a.Buyer", "ID": "string"},
                "a.Move": {"From": "a.Buyer", "To": "a.Buyer"},
                "a.OrderCopy": {"Buyer": "*a.Buyer", "ID": "string"},
                "a.Buyer": {"Email": "string"},
                "a.Other": {"X": "string"}}}"#,
        );
        let mut parents = Parents::new(&m);
        let mut complete = |request: &str, ty: &str, name: &str| {
            parents.complete(&[request.to_string()], vec![field(ty, name)])
        };
        let email = field("a.Buyer", "Email");
        assert_eq!(
            complete("a.Order", "a.Buyer", "Email"),
            Some(vec![field("a.Order", "Buyer"), email])
        );
        // two fields can hold it: only the whole request is sure
        assert_eq!(complete("a.Move", "a.Buyer", "Email"), Some(vec![]));
        // a converted struct
        assert_eq!(
            complete("a.Order", "a.OrderCopy", "ID"),
            Some(vec![field("a.Order", "ID")])
        );
        // the request cannot hold this message
        assert_eq!(complete("a.Order", "a.Other", "X"), None);
        // the type of the request is not known
        assert_eq!(complete("b.Unknown", "a.Buyer", "Email"), Some(vec![]));
    }

    const SHOP: &str = r#"{"entries": [{"func": "shop.Buy", "kind": "grpc", "contract": "c1", "params": [[1, "*a.Order"]]}],
        "fields": {"a.Order": {"ID": "1", "Buyer": "2"}, "a.Buyer": {"Email": "1"}},
        "types": {"a.Order": {"ID": "string", "Buyer": "*a.Buyer"}, "a.Buyer": {"Email": "string"}}}"#;

    #[test]
    fn a_getter_belongs_to_the_method_that_calls_it() {
        let m = methods(SHOP);
        let row = |function, rule| {
            rows("shop", &m, &[finding(function, rule, "log")])
                .remove(0)
                .input
        };
        let of_method = Input::Method {
            kind: "grpc".into(),
            contract: "c1".into(),
            field: "1".into(),
        };
        assert_eq!(row("shop.Buy", "(*a.Order).GetID"), of_method);
        let message = Input::Message {
            ty: "a.Order".into(),
            field: "1".into(),
        };
        assert_eq!(row("shop.read", "(*a.Order).GetID"), message);
        assert_eq!(
            row("shop.read", "net/http.Header.Get"),
            Input::Value {
                rule: "net/http.Header.Get".into()
            }
        );
    }

    #[test]
    fn the_best_row_stays() {
        let m = methods(SHOP);
        let mut guessed = finding("shop.Buy", "endpoint grpc @ fa%2eOrder%23ID", "log");
        guessed.tier = 2;
        guessed.guesses = vec!["dispatch: a call".into()];
        let sure = Finding {
            tier: 1,
            guesses: Vec::new(),
            ..guessed.clone()
        };
        let best = distinct(rows("shop", &m, &[guessed, sure]));
        assert_eq!(best.iter().map(|row| row.finding).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn rows_meet_at_a_field_of_a_contract() {
        let m = methods(SHOP);
        let billing = methods(
            &r#"{"entries": [{"func": "billing.Charge", "kind": "grpc", "contract": "KEY", "params": [[1, "*b.Charge"]]}],
            "fields": {"b.Charge": {"Payer": "3", "Note": "4"}, "b.Payer": {"Email": "1", "Name": "2"}},
            "types": {"b.Charge": {"Payer": "*b.Payer", "Note": "string"}, "b.Payer": {"Email": "string", "Name": "string"}}}"#
                .replace("KEY", &contract::key("b.Billing/Charge")),
        );
        let write = |wire: &str| {
            finding(
                "shop.Buy",
                "endpoint grpc @ fa%2eOrder%23ID",
                &format!("rpc|b.Billing/Charge|{wire}|x"),
            )
        };
        let read =
            |path: &str| finding("billing.Charge", &format!("endpoint grpc @ {path}"), "log");
        let mut all = rows("shop", &m, &[write("3"), write("3.1")]);
        all.extend(rows(
            "billing",
            &billing,
            &[
                read("fb%2eCharge%23Payer.fb%2ePayer%23Email"),
                read("fb%2eCharge%23Payer.fb%2ePayer%23Name"),
                read("fb%2eCharge%23Payer"),
                read("fb%2eCharge%23Note"),
            ],
        ));
        let index = Index::new(&all);
        // the row to the field 3.1 says where in the message 3 the value is
        assert_eq!(index.next(&all, 0), [4]);
        assert_eq!(index.next(&all, 1), [2, 4]);
        assert!(index.previous(&all, 3).is_empty());
        assert_eq!(index.previous(&all, 4), [0, 1]);
        // without that row, the message can hold the value in each field
        let only_message = vec![all[0].clone(), all[2].clone(), all[3].clone()];
        assert_eq!(Index::new(&only_message).next(&only_message, 0), [1, 2]);
    }
}
