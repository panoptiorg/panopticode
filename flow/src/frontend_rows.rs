//! Rows of the rule files that are for a frontend: how a library calls
//! functions of the program, and what its objects are when the types of the
//! library are not installed, what a client library sends to another service, and
//! how a handler answers. The engine checks the form of these rows; the
//! frontend uses them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A library calls functions of the program: a web framework calls its
/// handlers, a queue calls its consumers.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Entry {
    /// The library function that gets the functions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callee: Option<String>,
    /// The argument with the functions: `Arg(2)` is this argument and those
    /// behind it, `Arg(1).<object#handler>` is one part of an argument.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    /// Only when the first argument of the call is this text:
    /// `server.on('request', …)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// The decorator on a method.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decorator: Option<String>,
    /// The decorator on the class that has the first part of the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub under: Option<String>,
    /// The type that the program declares for the function.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub declared: Option<String>,
    /// Only functions with this number of parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<u32>,
    /// The type of each parameter, or an empty text.
    pub gives: Vec<String>,
    /// The parameters that are data from outside.
    pub request: Vec<u32>,
    /// `http`, `graphql`, …: the kind of the entry point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The method of HTTP, or the place that has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The place that has the path, or another name that callers use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The places of the topics whose messages the function gets: `Arg(1).<object#topics>.{}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<OneOrMore>,
    /// Another method of the same object has these places: `consumer.subscribe({ topic })`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscribe: Option<String>,
    /// The function runs before the handlers of the same router and of those
    /// below it. The address is the path below which it runs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub before: bool,
}

/// What the program reaches in this way has this type: `pino()` is a
/// `pino.BaseLogger`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Is {
    pub name: String,
    #[serde(rename = "type")]
    pub is: String,
}

/// A parameter with this decorator is data from outside, or has this type.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    pub decorator: String,
    #[serde(default)]
    pub request: bool,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    /// Where the value is on the wire: `body`, `query`, `path`, …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

/// An object that a library hands to a function of the program, and that holds
/// data from outside in some of its parts: the request of a web framework.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    #[serde(rename = "type")]
    pub is: String,
    /// `<object#body>`, `<object#events>{"data"}`. An empty text is the whole object.
    pub parts: Vec<String>,
    /// Where these parts are on the wire: `{ body = "<object#body>" }`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, OneOrMore>,
    /// The kind of the entry point for a function that has such a parameter and
    /// that no `entry` row describes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// One text, or a list of texts.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum OneOrMore {
    One(String),
    More(Vec<String>),
}

impl OneOrMore {
    fn all(&self) -> &[String] {
        match self {
            OneOrMore::One(one) => std::slice::from_ref(one),
            OneOrMore::More(all) => all,
        }
    }
}

/// A library function that sends a request, that adds something to one, or that
/// makes an object which sends requests.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Client {
    pub callee: String,
    /// The place of the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The place of the address in front of it. In a row without `address`: the
    /// object that the call gives has this base address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The places of the name of the host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<OneOrMore>,
    /// The method of HTTP, or the place that has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The call adds something to the request that made the object at this place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<OneOrMore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<OneOrMore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<OneOrMore>,
    /// The place of the topic, for a call that sends messages. `{}` in a place is each element of a list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The places of the message and of its key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<OneOrMore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<OneOrMore>,
    /// The place of the document of a GraphQL operation. Such a call has no address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
    /// The place of the variables of the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<String>,
    /// The call only makes the function that sends: its place in the result, `Return(0)["0"]` for
    /// `const [save] = useMutation(DOCUMENT)`. `variables` and `answer` are places at the call of this function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sends: Option<String>,
    /// The place of the name of the data: `set("x-user", user)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The place of the body of the answer: `Return(0).<object#data>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// How a handler of the program answers a request: it has a parameter of this
/// type, or gives a result of this type or of this function.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Answer {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callee: Option<String>,
    /// The part with the data.
    pub part: String,
    /// The result of a handler with such a parameter is an answer too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub result: bool,
}

/// A library call puts a path in front of the addresses of a router:
/// `app.use('/orders', orders)`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub callee: String,
    /// The router: `Arg(2)` is this argument and those behind it,
    /// `Arg(1).Parameter(0)` is what the function in the argument gets,
    /// `Return(0)` is what the call gives, `Arg(0)` is the object of the call.
    pub router: String,
    /// The place that has the path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Rows {
    #[serde(default)]
    pub entry: Vec<Entry>,
    #[serde(default)]
    pub is: Vec<Is>,
    #[serde(default)]
    pub parameter: Vec<Parameter>,
    #[serde(default)]
    pub message: Vec<Message>,
    #[serde(default)]
    pub client: Vec<Client>,
    #[serde(default)]
    pub answer: Vec<Answer>,
    #[serde(default)]
    pub mount: Vec<Mount>,
}

/// The names of the functions and types that the rows of a rule file are for.
pub fn names(text: &str) -> Result<Vec<String>, String> {
    let file: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let rows = file
        .iter()
        .filter(|(kind, _)| *kind != "class")
        .filter_map(|(_, rows)| rows.as_array())
        .flatten()
        .filter_map(toml::Value::as_table);
    let mut out = Vec::new();
    for row in rows {
        for key in ["callee", "function", "name", "type"] {
            match row.get(key) {
                Some(toml::Value::String(name)) => out.push(name.clone()),
                Some(toml::Value::Array(names)) => {
                    out.extend(names.iter().filter_map(|n| n.as_str()).map(str::to_string))
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// The packages that the name of a function can be of: `@acme/log` for
/// `@acme/log.Logger.info`. A name of a package can have a point, so
/// `socket.io.Server.on` can be of `socket` or of `socket.io`.
pub fn packages(name: &str) -> impl Iterator<Item = &str> {
    let scope = match name.starts_with('@') {
        true => name.find('/').map_or(name.len(), |i| i + 1),
        false => 0,
    };
    let is_part = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let word = |from: usize| {
        let rest = &name[from..];
        let end = rest.find(|c| !is_part(c)).unwrap_or(rest.len());
        (end > 0).then_some(from + end)
    };
    let first = word(scope);
    let second = first
        .filter(|&end| name[end..].starts_with('.'))
        .and_then(|end| word(end + 1));
    [first, second]
        .into_iter()
        .flatten()
        .map(|end| &name[..end])
}

impl Rows {
    /// The rows of several rule files.
    pub fn of(texts: &[&str]) -> Result<Rows, String> {
        let mut all = Rows::default();
        for text in texts {
            let part: Rows = toml::from_str(text).map_err(|e| e.to_string())?;
            part.check()?;
            all.add(part);
        }
        Ok(all)
    }

    pub fn add(&mut self, more: Rows) {
        self.entry.extend(more.entry);
        self.is.extend(more.is);
        self.parameter.extend(more.parameter);
        self.message.extend(more.message);
        self.client.extend(more.client);
        self.answer.extend(more.answer);
        self.mount.extend(more.mount);
    }

    pub fn is_empty(&self) -> bool {
        self.entry.is_empty()
            && self.is.is_empty()
            && self.parameter.is_empty()
            && self.message.is_empty()
            && self.client.is_empty()
            && self.answer.is_empty()
            && self.mount.is_empty()
    }

    pub fn check(&self) -> Result<(), String> {
        self.entry.iter().try_for_each(Entry::check)?;
        self.client.iter().try_for_each(Client::check)?;
        self.answer.iter().try_for_each(Answer::check)?;
        self.mount.iter().try_for_each(Mount::check)?;
        for m in &self.message {
            if m.parts.is_empty() || !m.parts.iter().all(|p| path_is_right(p)) {
                return Err(format!(
                    "the message row for {} needs `parts` such as \"<object#body>\"",
                    m.is
                ));
            }
            let placed = m.places.values().flat_map(OneOrMore::all);
            if let Some(part) = placed.into_iter().find(|&p| !m.parts.contains(p)) {
                return Err(format!(
                    "the message row for {}: `places` has {part:?}, which is not in `parts`",
                    m.is
                ));
            }
            m.places.keys().try_for_each(|p| check_place(&m.is, p))?;
        }
        for p in &self.parameter {
            if !p.request && p.is.is_none() {
                return Err(format!(
                    "the parameter row for {} needs `request = true` or `type`",
                    p.decorator
                ));
            }
            let place = p.place.iter();
            place
                .into_iter()
                .try_for_each(|place| check_place(&p.decorator, place))?;
        }
        Ok(())
    }
}

impl Entry {
    fn check(&self) -> Result<(), String> {
        let ways = [&self.callee, &self.decorator, &self.declared];
        let name = match ways.iter().filter_map(|w| w.as_ref()).collect::<Vec<_>>()[..] {
            [one] => one,
            _ => return Err("an entry row has `callee`, `decorator` or `type`".into()),
        };
        let wrong = |what: &str| Err(format!("the entry row for {name}: {what}"));
        if self.callee.is_none() && self.handler.is_some() {
            return wrong("`handler` is only for a row with `callee`");
        }
        if self.callee.is_none() && self.event.is_some() {
            return wrong("`event` is only for a row with `callee`");
        }
        if self.decorator.is_none() && self.under.is_some() {
            return wrong("`under` is only for a row with `decorator`");
        }
        if self.before && (self.callee.is_none() || self.kind.is_none() || self.method.is_some()) {
            return wrong(
                "`before` is only for a row with `callee` and `kind`, and without `method`",
            );
        }
        let is_place = |text: &String| text.starts_with("Arg(") && place_is_right(text);
        if self.handler.as_ref().is_some_and(|h| !is_place(h)) {
            return wrong("`handler` is a place such as \"Arg(1)\" or \"Arg(1).<object#handler>\"");
        }
        for place in [&self.method, &self.address].into_iter().flatten() {
            if place.starts_with("Arg(") && !place_is_right(place) {
                return wrong(&format!("{place} is no place"));
            }
        }
        let topics = self.topic.iter().flat_map(OneOrMore::all);
        for place in topics.clone() {
            if !is_place(place) {
                return wrong(&format!("{place} is no place"));
            }
        }
        if topics.count() > 0 && (self.address.is_some() || self.kind.is_none()) {
            return wrong("`topic` needs a `kind`, and stands in place of `address`");
        }
        if self.subscribe.is_some() && (self.topic.is_none() || self.callee.is_none()) {
            return wrong("`subscribe` belongs to a `topic` in a row with `callee`");
        }
        if self.kind.is_none() && (self.address.is_some() || !self.request.is_empty()) {
            return wrong("`address` and `request` need a `kind`");
        }
        if self.kind.is_none() && self.gives.is_empty() {
            return wrong("the row says nothing: it needs `kind` or `gives`");
        }
        Ok(())
    }
}

/// The places of a request on the wire.
const PLACES: [&str; 7] = ["body", "query", "path", "headers", "args", "value", "key"];

fn check_place(row: &str, place: &str) -> Result<(), String> {
    match PLACES.contains(&place) {
        true => Ok(()),
        false => Err(format!(
            "the row for {row}: {place:?} is no place of a request ({})",
            PLACES.join(", ")
        )),
    }
}

impl Client {
    fn check(&self) -> Result<(), String> {
        let name = &self.callee;
        let wrong = |what: &str| Err(format!("the client row for {name}: {what}"));
        if name.is_empty() {
            return Err("a client row needs `callee`".into());
        }
        let starts = [&self.address, &self.request, &self.document, &self.topic];
        let starts = starts.into_iter().flatten().count();
        if starts > 1 || (starts == 0 && self.base.is_none()) {
            return wrong("the row has `address`, `request`, `document`, `topic`, or only `base`");
        }
        if self.variables.is_some() && self.document.is_none() {
            return wrong("`variables` belongs to a `document`");
        }
        if (self.value.is_some() || self.key.is_some()) && self.topic.is_none() {
            return wrong("`value` and `key` belong to a `topic`");
        }
        if self.sends.is_some() && self.document.is_none() {
            return wrong("`sends` belongs to a `document`");
        }
        let results = [("answer", &self.answer), ("sends", &self.sends)];
        for (key, place) in results {
            if place.as_ref().is_some_and(|p| !part_is_right("Return(", p)) {
                return wrong(&format!(
                    "`{key}` is a place such as \"Return(0).<object#body>\""
                ));
            }
        }
        let data = [
            &self.host,
            &self.body,
            &self.query,
            &self.headers,
            &self.value,
            &self.key,
        ];
        let data = data.into_iter().flatten().flat_map(OneOrMore::all);
        let one = [
            &self.address,
            &self.base,
            &self.request,
            &self.document,
            &self.variables,
            &self.topic,
            &self.name,
        ];
        for place in one.into_iter().flatten().chain(data) {
            if !place_is_right(place) {
                return wrong(&format!(
                    "{place} is no place such as \"Arg(1).<object#body>\""
                ));
            }
        }
        let method = self.method.as_ref();
        if method.is_some_and(|m| m.starts_with("Arg(") && !place_is_right(m)) {
            return wrong("`method` is a word such as POST, or a place");
        }
        Ok(())
    }
}

impl Answer {
    fn check(&self) -> Result<(), String> {
        let name = match (&self.is, &self.callee) {
            (Some(name), None) | (None, Some(name)) => name,
            _ => return Err("an answer row has `type` or `callee`".into()),
        };
        if !path_is_right(&self.part) {
            return Err(format!(
                "the answer row for {name} needs a `part` such as \"<object#body>\""
            ));
        }
        Ok(())
    }
}

impl Mount {
    fn check(&self) -> Result<(), String> {
        let place = self.router.strip_suffix(')').and_then(|t| {
            let (place, n) = t.rsplit_once(".Parameter(")?;
            n.parse::<u32>().is_ok().then_some(place)
        });
        let router = place.unwrap_or(&self.router);
        if router != "Return(0)" && !place_is_right(router) {
            return Err(format!(
                "the mount row for {}: `router` is a place such as \"Arg(2)\", \"Arg(1).Parameter(0)\" or \"Return(0)\"",
                self.callee
            ));
        }
        match &self.address {
            Some(place) if !place_is_right(place) => Err(format!(
                "the mount row for {}: {place} is no place",
                self.callee
            )),
            _ => Ok(()),
        }
    }
}

/// `Arg(n)`, then a path.
fn place_is_right(text: &str) -> bool {
    part_is_right("Arg(", text)
}

fn part_is_right(start: &str, text: &str) -> bool {
    let place = text.strip_prefix(start).and_then(|t| t.split_once(')'));
    place.is_some_and(|(n, path)| n.parse::<u32>().is_ok() && path_is_right(path))
}

/// `<object#name>`, `{}` and `["name"]`, one behind the other, with or without
/// dots between them.
fn path_is_right(text: &str) -> bool {
    let mut left = text.trim_start_matches('.');
    while !left.is_empty() {
        let rest = if let Some(rest) = left.strip_prefix("{}") {
            Some(rest)
        } else if let Some(name) = left.strip_prefix("<object#") {
            name.split_once('>')
                .filter(|(n, _)| !n.is_empty())
                .map(|x| x.1)
        } else {
            let key = left.strip_prefix("[\"").and_then(|k| k.split_once("\"]"));
            key.filter(|(k, _)| !k.is_empty()).map(|x| x.1)
        };
        let Some(rest) = rest else {
            return false;
        };
        left = rest.trim_start_matches('.');
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_several_files_are_one_list() {
        let web = r#"
            [[entry]]
            callee = "web.Router.get"
            handler = "Arg(2)"
            kind = "http"
            method = "GET"
            address = "Arg(1)"
            gives = ["web.Request", ""]

            [[sink]]
            callee = "web.Response.redirect"
            arg = 1
            class = "redirect"
        "#;
        let log = r#"
            [[is]]
            name = "log()"
            type = "log.Logger"

            [[message]]
            type = "web.Request"
            parts = ["<object#body>", "<object#events>[\"data\"]", ""]
        "#;
        let rows = Rows::of(&[web, log]).unwrap();
        assert_eq!(rows.entry.len(), 1);
        let json = serde_json::to_value(&rows).unwrap();
        assert_eq!(json["entry"][0]["address"], "Arg(1)");
        assert_eq!(json["entry"][0].get("decorator"), None);
        assert_eq!(json["is"][0]["type"], "log.Logger");
        assert_eq!(rows.message[0].parts.len(), 3);
    }

    #[test]
    fn rows_for_requests_and_answers() {
        let text = r#"
            [[client]]
            callee = "web.post"
            address = "Arg(0)"
            method = "POST"
            body = ["Arg(1).<object#json>", "Arg(1).<object#form>"]
            headers = "Arg(1).<object#headers>"
            answer = "Return(0).<object#data>"

            [[client]]
            callee = "web.client"
            base = "Arg(0).<object#base>"

            [[client]]
            callee = "web.post().send"
            request = "Arg(0)"
            body = "Arg(1)"

            [[client]]
            callee = "queue.Producer.send"
            topic = "Arg(1).<object#topic>"
            value = "Arg(1).<object#messages>.{}.<object#value>"
            key = "Arg(1).<object#messages>.{}.<object#key>"

            [[entry]]
            callee = "queue.Consumer.run"
            handler = "Arg(1)"
            kind = "message"
            topic = ["Arg(1).<object#topic>", "Arg(1).<object#topics>.{}"]
            subscribe = "queue.Consumer.subscribe"

            [[client]]
            callee = "graph.query"
            document = "Arg(0)"
            variables = "Arg(1).<object#variables>"

            [[client]]
            callee = "graph.useMutation"
            document = "Arg(0)"
            sends = 'Return(0)["0"]'
            variables = "Arg(0).<object#variables>"

            [[answer]]
            type = "web.Response"
            part = "<object#body>"

            [[message]]
            type = "web.Request"
            parts = ["<object#body>", "<object#ip>"]
            places = { body = "<object#body>" }

            [[parameter]]
            decorator = "web.Param"
            request = true
            place = "path"
        "#;
        let rows = Rows::of(&[text]).unwrap();
        assert_eq!((rows.client.len(), rows.answer.len()), (6, 1));
        let json = serde_json::to_value(&rows).unwrap();
        assert_eq!(json["client"][0]["body"][1], "Arg(1).<object#form>");
        assert_eq!(json["client"][0]["headers"], "Arg(1).<object#headers>");
        assert_eq!(json["message"][0]["places"]["body"], "<object#body>");
    }

    #[test]
    fn a_name_can_have_the_name_of_a_package() {
        let of = |name| packages(name).collect::<Vec<_>>();
        assert_eq!(
            of("@acme/log.Logger.info"),
            ["@acme/log", "@acme/log.Logger"]
        );
        assert_eq!(of("socket.io.Server.on"), ["socket", "socket.io"]);
        assert_eq!(of("svelte/store.get"), ["svelte"]);
        assert_eq!(of("fetch"), ["fetch"]);
        assert!(of("?.trim").is_empty());
        assert!(of("@acme").is_empty());
    }

    #[test]
    fn a_class_is_no_function() {
        let text = r#"
            [[class]]
            name = "log"
            accepts = ["remote"]

            [[neutral]]
            callee = ["ky.get", "ky.head"]
        "#;
        assert_eq!(names(text).unwrap(), ["ky.get", "ky.head"]);
    }

    #[test]
    fn a_wrong_row_is_an_error() {
        let wrong = [
            "[[entry]]\nkind = \"http\"",
            "[[entry]]\ncallee = \"a\"\ndecorator = \"b\"\nkind = \"http\"",
            "[[entry]]\ncallee = \"a\"",
            "[[entry]]\ncallee = \"a\"\nhandler = \"Arg(1)\"\nkind = \"http\"\nmethod = \"GET\"\nbefore = true",
            "[[entry]]\ntype = \"a\"\nkind = \"http\"\nbefore = true",
            "[[entry]]\ncallee = \"a\"\nkind = \"http\"\nhandler = \"Arg(x)\"",
            "[[entry]]\ncallee = \"a\"\nkind = \"http\"\nhandler = \"Arg(1).handler\"",
            "[[entry]]\ndecorator = \"a\"\nkind = \"http\"\nhandler = \"Arg(1)\"",
            "[[entry]]\ncallee = \"a\"\nkind = \"http\"\nhandlers = \"Arg(1)\"",
            "[[entry]]\ndecorator = \"a\"\nkind = \"http\"\nevent = \"request\"",
            "[[parameter]]\ndecorator = \"a\"",
            "[[message]]\ntype = \"a\"\nparts = []",
            "[[message]]\ntype = \"a\"\nparts = [\"body\"]",
            "[[message]]\ntype = \"a\"\nparts = [\"{data}\"]",
            "[[message]]\ntype = \"a\"\nparts = [\"\"]\nplaces = { body = \"<object#b>\" }",
            "[[message]]\ntype = \"a\"\nparts = [\"\"]\nplaces = { bodies = \"\" }",
            "[[client]]\ncallee = \"a\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nrequest = \"Arg(1)\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\ndocument = \"Arg(1)\"",
            "[[entry]]\ncallee = \"a\"\nhandler = \"Arg(1)\"\nkind = \"message\"\nsubscribe = \"b\"",
            "[[entry]]\ncallee = \"a\"\nhandler = \"Arg(1)\"\nkind = \"message\"\ntopic = \"orders\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nvalue = \"Arg(1)\"",
            "[[client]]\ncallee = \"a\"\ndocument = \"Arg(0)\"\nsends = \"Arg(0)\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nsends = \"Return(0)\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nvariables = \"Arg(1)\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0).url\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nanswer = \"Arg(0)\"",
            "[[client]]\ncallee = \"a\"\naddress = \"Arg(0)\"\nbodies = \"Arg(0)\"",
            "[[answer]]\npart = \"<object#body>\"",
            "[[answer]]\ntype = \"a\"\npart = \"body\"",
        ];
        for text in wrong {
            assert!(Rows::of(&[text]).is_err(), "{text}");
        }
    }
}
