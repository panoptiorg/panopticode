//! `Limits::overwrites`: `t.name = "***"; log(t)` does not log the old name.
//!
//! The programs are texts, one thing that the function does on each line:
//!
//! ```text
//! func mask(o)             a function and its parameters
//!   o.name = 0             a store; `0` is a constant
//!   s = o.name             a load
//!   c = &o.name            the address of a place
//!   c.* = 0                a store through the address
//!   p = &o.part            the address of a struct that lies inside the object
//!   s = get                outside data
//!   a = b                  a copy
//!   v1 = v but name        the next version of a struct: a copy without the
//!                          field, which has its new value before the copy
//!   fill o                 a library puts outside data somewhere into `o`
//!   decode s o             a library puts what it reads in `s` somewhere into `o`
//!   o = wrap s             a library makes an object with `s` in the field `body`
//!   o = clone p            a library makes a new object with the same values
//!   p = view o             a library makes an object that stands for `o`
//!   p = head o             a library gives the object in the field `head`
//!   o = recv p             the next message from the stream `p`, a new object
//!   s = text o             a method of a library that gives the text of `o`
//!   other o                a function of a library that has no rule
//!   log s                  the sink; a whole object can go there too
//!   mask o                 a call; `go mask o` and `defer mask o`
//!   o = make s             a call with a result
//!   return s
//!   -> 1 2                 the end of a block, and the blocks that can follow
//! ```
//!
//! The first letter of a variable is its type: `o` and `p` a pointer to a
//! struct, `v` a struct, `f` a function, `m` a map, `c` a pointer to a text,
//! and any other letter a text. `nil` is a pointer without an object. A read of a
//! field `body` is a start, and so is `text o`. `func main(self o)`: `o` is the
//! receiver.

use std::collections::BTreeMap;

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::ir::*;
use flow::proto;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "src.Fill"
out = "ArgOut(0)"
kind = "remote"

[[source]]
field = "Message#body"
kind = "remote"

[[source]]
callee = "(Message).Text"
out = "Return(0)"
kind = "remote"
getter = true

[[summary]]
callee = "src.Wrap"
from = "Arg(0)"
to = "Return(0).body"
flow = "value"

[[summary]]
callee = "src.Decode"
from = "Arg(0)"
to = "ArgOut(1)"
flow = "taint"

[[summary]]
callee = "src.Clone"
from = "Arg(0)"
to = "Return(0)"
flow = "copy"

[[summary]]
callee = "src.View"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "src.Head"
from = "Arg(0).head"
to = "Return(0)"
flow = "value"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

fn class(name: &str) -> proto::TypeClass {
    use proto::TypeClass::*;
    match name.as_bytes()[0] {
        b'o' | b'p' => TypeStructPointer,
        b'v' => TypeStruct,
        b'f' => TypeFunction,
        b'm' => TypeMap,
        b'c' => TypePointer,
        _ => TypeString,
    }
}

/// The part of an object, by its name in the text.
fn part(p: &mut Program, name: &str) -> Content {
    if name == "*" {
        Content::deref()
    } else {
        p.field_def("Message", name, "")
    }
}

/// One function while its text is read.
struct Text {
    b: FuncBuilder,
    names: BTreeMap<String, NodeId>,
    /// The steps and the calls of the block so far.
    block: proto::Block,
    blocks: Vec<proto::Block>,
    /// The number of steps before each call, and the kind of the call.
    calls: Vec<(u32, proto::SiteKind)>,
}

impl Text {
    fn node(&mut self, p: &mut Program, name: &str) -> NodeId {
        if name == "0" {
            return self.b.constant(p, "0", proto::TypeClass::TypeString);
        }
        if name == "nil" {
            return self
                .b
                .constant(p, "nil", proto::TypeClass::TypeStructPointer);
        }
        if let Some(n) = self.names.get(name) {
            return *n;
        }
        let n = match p.funcs.iter().position(|f| f.name == name) {
            Some(f) => self.b.func_ref(f as u32),
            None => self.b.local(class(name)),
        };
        self.names.insert(name.to_string(), n);
        n
    }

    fn call(
        &mut self,
        p: &mut Program,
        callee: &str,
        args: &[&str],
        result: Option<&str>,
        kind: proto::SiteKind,
    ) {
        let args: Vec<NodeId> = args.iter().map(|a| self.node(p, a)).collect();
        let results: Vec<proto::TypeClass> = result.map(class).into_iter().collect();
        let steps = self.block.steps;
        let out = if callee == "recv" {
            // the frontend states what the call gives: a load from the stream
            let c = static_call(p.extern_callee("src.Recv"));
            let kind = proto::Dispatch::Static;
            let (site, out) = self.b.call(kind, c, false, &args, &results);
            self.b.site_stated(site);
            let next = part(p, "recv");
            self.b.load(args[0], next, out[0]);
            self.block.steps += 1;
            out
        } else if callee.starts_with('f') && self.names.contains_key(callee) {
            self.b.call_value(self.names[callee], &args, &results).1
        } else {
            let c = match callee {
                "get" => p.extern_callee("src.Get"),
                "log" => p.extern_callee("log.Do"),
                "decode" => p.extern_callee("src.Decode"),
                "wrap" => p.extern_callee("src.Wrap"),
                "clone" => p.extern_callee("src.Clone"),
                "view" => p.extern_callee("src.View"),
                "head" => p.extern_callee("src.Head"),
                "text" => p.extern_callee("(Message).Text"),
                "other" => p.extern_callee("src.Other"),
                "fill" if !p.funcs.iter().any(|x| x.name == callee) => p.extern_callee("src.Fill"),
                f => Callee::Func(p.funcs.iter().position(|x| x.name == f).expect(f) as u32),
            };
            self.b
                .call(
                    proto::Dispatch::Static,
                    static_call(c),
                    false,
                    &args,
                    &results,
                )
                .1
        };
        self.calls.push((steps, kind));
        self.block.sites += 1;
        if let Some(r) = result {
            let first = !self.names.contains_key(r);
            let to = self.node(p, r);
            self.b.copy(out[0], to);
            self.block.steps += 1;
            if first && class(r) == proto::TypeClass::TypeStructPointer {
                // the variable has no other value: both are one object
                self.b.same(out[0], to);
            }
        }
    }

    fn line(&mut self, p: &mut Program, line: &str) {
        use proto::SiteKind::*;
        let words: Vec<&str> = line.split([' ', '=']).filter(|w| !w.is_empty()).collect();
        let library = ["get", "wrap", "clone", "view", "head", "text", "recv"];
        let callee = |w: &str| library.contains(&w) || p.funcs.iter().any(|f| f.name == w);
        match words[..] {
            ["->", ..] => {
                let mut b = std::mem::take(&mut self.block);
                b.succs = words[1..].iter().map(|w| w.parse().unwrap()).collect();
                self.blocks.push(b);
            }
            ["return", x] => {
                let (x, r, class) = (self.node(p, x), self.b.ret(0, class(x)), class(x));
                self.b.copy(x, r);
                if class == proto::TypeClass::TypeStructPointer {
                    // the frontend says that both are one object
                    self.b.same(x, r);
                }
                self.block.steps += 1;
            }
            [to, from, "but", f] => {
                let (x, to, f) = (self.node(p, from), self.node(p, to), part(p, f));
                self.b.copy_clearing(x, to, f);
                self.block.steps += 1;
            }
            ["go", f, ref args @ ..] => self.call(p, f, args, None, SiteGo),
            ["defer", f, ref args @ ..] => self.call(p, f, args, None, SiteDefer),
            [f, ref args @ ..] if !line.contains('=') => self.call(p, f, args, None, SiteCall),
            [to, f, ref args @ ..] if callee(f) && !to.contains('.') => {
                self.call(p, f, args, Some(to), SiteCall)
            }
            [to, from] if from.starts_with('&') => {
                // the frontend reads the place and stores the value back
                let (o, f) = from[1..].split_once('.').unwrap();
                let (o, f, c) = (self.node(p, o), part(p, f), self.node(p, to));
                if class(to) == proto::TypeClass::TypeStructPointer {
                    self.b.load(o, f, c);
                    self.b.store(c, f, o);
                    self.block.steps += 2;
                    return;
                }
                let (x, y) = (
                    self.b.local(proto::TypeClass::TypeString),
                    self.b.local(proto::TypeClass::TypeString),
                );
                self.b.load(o, f, x);
                self.b.store(x, Content::deref(), c);
                self.b.load(c, Content::deref(), y);
                self.b.store(y, f, o);
                self.block.steps += 4;
            }
            [to, from] => {
                match (to.split_once('.'), from.split_once('.')) {
                    (Some((o, f)), None) => {
                        let (x, o, f) = (self.node(p, from), self.node(p, o), part(p, f));
                        self.b.store(x, f, o);
                    }
                    (None, Some((o, f))) => {
                        let (o, f, to) = (self.node(p, o), part(p, f), self.node(p, to));
                        self.b.load(o, f, to);
                    }
                    (None, None) => {
                        let (x, to) = (self.node(p, from), self.node(p, to));
                        self.b.copy(x, to);
                    }
                    _ => panic!("{line}"),
                }
                self.block.steps += 1;
            }
            _ => panic!("{line}"),
        }
    }
}

fn program(text: &str) -> Program {
    let mut p = Program::new();
    let heads = |l: &str| l.trim().strip_prefix("func ").map(|h| h.to_string());
    let ids: Vec<u32> = text
        .lines()
        .filter_map(heads)
        .map(|h| p.declare(h.split('(').next().unwrap()))
        .collect();
    for (id, h) in ids.iter().zip(text.lines().filter_map(heads)) {
        p.funcs[*id as usize].name = h.split('(').next().unwrap().to_string();
    }
    let mut open: Option<(u32, Text)> = None;
    let mut ids = ids.into_iter();
    let close = |p: &mut Program, open: Option<(u32, Text)>| {
        let Some((id, mut t)) = open else { return };
        t.blocks.push(t.block);
        t.b.ordered = true;
        t.b.finish(p);
        let f = &mut p.funcs[id as usize].flow;
        f.blocks = t.blocks;
        for (s, (step, kind)) in f.sites.iter_mut().zip(t.calls) {
            s.step = step;
            s.kind = kind as i32;
        }
    };
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(h) = heads(line) {
            close(&mut p, open.take());
            let (name, params) = h.split_once('(').unwrap();
            let id = ids.next().unwrap();
            let mut t = Text {
                b: FuncBuilder::new(id, name),
                names: BTreeMap::new(),
                block: proto::Block::default(),
                blocks: Vec::new(),
                calls: Vec::new(),
            };
            for (i, x) in params
                .trim_end_matches(')')
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .enumerate()
            {
                let n = match x.strip_prefix("self ") {
                    Some(o) => t.b.receiver(class(o)),
                    None => t.b.param(i as u32, class(x)),
                };
                t.names.insert(x.trim_start_matches("self ").to_string(), n);
            }
            open = Some((id, t));
        } else {
            open.as_mut().unwrap().1.line(&mut p, line);
        }
    }
    close(&mut p, open);
    let (body, message) = (part(&mut p, "body"), p.type_id("Message"));
    let pointer = p.type_id("*Message");
    for n in p.funcs.iter_mut().flat_map(|f| &mut f.flow.nodes) {
        n.r#type = match n.type_class() {
            proto::TypeClass::TypeStruct => message,
            proto::TypeClass::TypeStructPointer => pointer,
            _ => n.r#type,
        };
    }
    let steps = p.funcs.iter_mut().flat_map(|f| &mut f.flow.steps);
    for st in steps.filter(|st| st.op() == proto::Op::Load) {
        if st.content.as_ref().map(content_of) == Some(body) {
            st.decl_types = vec![message];
        }
    }
    p
}

/// The findings of the program, after the checker agreed with each route.
fn solve(p: &Program, overwrites: bool) -> Vec<JFinding> {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.limits.overwrites = overwrites;
    s.solve_all();
    let found = flow::cli::findings_json(&p, &cat, &s.findings());
    let report = flow::check::check_routes(&p, &cat, &found);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    found
}

/// The number of findings without the option and with it.
fn findings(p: Program) -> (usize, usize) {
    (solve(&p, false).len(), solve(&p, true).len())
}

#[track_caller]
fn gone(text: &str) {
    assert_eq!(findings(program(text)), (1, 0), "{text}");
}

#[track_caller]
fn stays(text: &str) {
    assert_eq!(findings(program(text)), (1, 1), "{text}");
}

/// No finding, also without the option.
#[track_caller]
fn never(text: &str) {
    assert_eq!(findings(program(text)), (0, 0), "{text}");
}

#[test]
fn a_store_before_the_reader() {
    gone("func main()\n s = get\n o.name = s\n o.name = 0\n r = o.name\n log r");
    stays("func main()\n s = get\n o.name = 0\n o.name = s\n r = o.name\n log r");
    stays("func main()\n s = get\n o.name = s\n o.other = 0\n r = o.name\n log r");
    stays("func main()\n s = get\n o.name = s\n p.name = 0\n r = o.name\n log r");
}

#[test]
fn a_reader_of_the_whole_object() {
    gone("func main()\n s = get\n o.name = s\n o.name = 0\n log o");
    stays("func main()\n s = get\n o.name = s\n o.other = s\n o.name = 0\n log o");
    stays("func main()\n s = get\n o.name = s\n log o\n o.name = 0");
}

#[test]
fn a_place_inside_of_a_place() {
    gone("func main()\n s = get\n v.name = s\n o.part = v\n v2.x = 0\n o.part = v2\n v3 = o.part\n log v3");
    stays("func main()\n s = get\n v.name = s\n v.other = 0\n o.part = v\n v3 = o.part\n log v3");
}

#[test]
fn a_store_on_a_branch() {
    // 0 -> 1 | 2 -> 3
    let branch = |a: &str, b: &str| {
        format!("func main()\n s = get\n o.name = s\n -> 1 2\n {a} = 0\n -> 3\n {b} = 0\n -> 3\n r = o.name\n log r")
    };
    stays(&branch("o.name", "o.other"));
    gone(&branch("o.name", "o.name"));
}

#[test]
fn a_store_in_a_loop() {
    // 0 -> 1 -> 2 -> 1, 1 -> 3: perhaps no round runs
    stays("func main()\n s = get\n o.name = s\n -> 1\n -> 2 3\n o.name = 0\n -> 1\n r = o.name\n log r");
    // the reader runs first in each round, and the value of the round before is gone
    gone("func main()\n s = get\n -> 1\n -> 2 3\n r = o.name\n log r\n o.name = s\n o.name = 0\n -> 1\n x = 0");
    stays("func main()\n s = get\n -> 1\n -> 2 3\n r = o.name\n log r\n o.name = 0\n o.name = s\n -> 1\n x = 0");
}

#[test]
fn a_new_object_in_each_round() {
    let new = "func new()\n return o\n";
    gone(&format!("{new}func main()\n s = get\n -> 1\n -> 2 3\n o = new\n r = o.name\n log r\n o.name = s\n -> 1\n x = 0"));
    stays(&format!("{new}func main()\n s = get\n o = new\n -> 1\n -> 2 3\n r = o.name\n log r\n o.name = s\n -> 1\n x = 0"));
}

#[test]
fn a_function_that_always_renews_the_place() {
    let main = "func main()\n s = get\n o.name = s\n mask o\n r = o.name\n log r";
    gone(&format!("func mask(o)\n o.name = 0\n{main}"));
    gone(&format!(
        "func set(o)\n o.name = 0\nfunc mask(o)\n set o\n{main}"
    ));
    gone(&format!(
        "func set(o)\n o.name = 0\nfunc mask(o)\n defer set o\n{main}"
    ));
    stays(&format!("func mask(o)\n o.other = 0\n{main}"));
    stays(&format!(
        "func mask(o)\n -> 1 2\n o.name = 0\n -> 2\n x = 0\n{main}"
    ));
    stays(&format!(
        "func set(o)\n o.name = 0\nfunc mask(o)\n go set o\n{main}"
    ));
    stays(&format!(
        "func mask(o)\n o.name = 0\n s = get\n o.name = s\n{}",
        main.replace("s = get\n", "s = 0\n")
    ));
}

#[test]
fn a_copy_of_a_struct() {
    gone("func main()\n s = get\n v.name = s\n v2 = v\n v2.name = 0\n log v2");
    stays("func main()\n s = get\n v.name = s\n v2 = v\n v2.name = 0\n log v");
    gone("func safe(v)\n v2 = v\n v2.name = 0\n return v2\nfunc main()\n s = get\n v.name = s\n v2 = safe v\n log v2");
    stays("func safe(v)\n v2 = v\n v2.name = 0\n return v2\nfunc main()\n s = get\n v.name = s\n v.b = s\n v2 = safe v\n log v2");
}

#[test]
fn a_store_through_a_pointer_from_a_field() {
    gone("func main()\n s = get\n o.name = s\n p.in = o\n p1 = p.in\n p1.name = 0\n p2 = p.in\n r = p2.name\n log r");
    // the field gets another object between the load and the store
    stays(
        "func main()\n s = get\n o.name = s\n p1 = p.in\n p.in = o\n p1.name = 0\n p2 = p.in\n r = p2.name\n log r",
    );
}

/// What a function gives back can be seen in the middle by code that it runs:
/// a function value that holds the object.
#[test]
fn a_value_that_other_code_can_see_in_the_middle() {
    let show = |f: &str| {
        format!(
            "func show(o)\n r = o.name\n log r\nfunc fill(o, f)\n s = get\n o.name = s\n {f} o\n o.name = 0\nfunc main()\n fill o show"
        )
    };
    stays(&show("f"));
}

#[test]
fn a_function_without_an_order_keeps_each_value() {
    let mut p = program("func main()\n s = get\n o.name = s\n o.name = 0\n r = o.name\n log r");
    p.funcs[0].ordered = false;
    assert_eq!(findings(p), (1, 1));
}

/// A function gives a field a value and hands the object on: a second name of
/// it sees what comes later.
#[test]
fn a_function_that_hands_the_object_on() {
    let reset = "func reset(o)\n o.name = 0\n return o\n";
    stays(&format!(
        "{reset}func main()\n s = get\n p = reset o\n o.name = s\n r = p.name\n log r"
    ));
    stays(&format!(
        "{reset}func main()\n s = get\n p = reset o\n p.name = s\n r = o.name\n log r"
    ));
    gone(&format!(
        "{reset}func main()\n s = get\n o.name = s\n p = reset o\n r = p.name\n log r"
    ));
    let add = "func add(p, o)\n o.name = 0\n p.in = o\n";
    stays(&format!(
        "{add}func main()\n s = get\n add p o\n o.name = s\n o1 = p.in\n r = o1.name\n log r"
    ));
    stays(&format!(
        "{add}func main()\n s = get\n add p o\n o1 = p.in\n o1.name = s\n r = o.name\n log r"
    ));
}

/// The object goes into another one before the data comes. The next round has a
/// new object, but the old one is still there.
#[test]
fn an_object_that_a_loop_keeps() {
    let new = "func new()\n return o\n";
    stays(&format!(
        "{new}func main()\n s = get\n -> 1\n -> 2 3\n o = new\n p.in = o\n o.name = s\n -> 1\n o1 = p.in\n r = o1.name\n log r"
    ));
    // `var last *T`: nothing, or the object of the last round
    stays(&format!(
        "{new}func main()\n s = get\n p = 0\n -> 1\n -> 2 3\n o = new\n o.name = s\n p = o\n -> 1\n r = p.name\n log r"
    ));
    // the variable gets the same object in each round
    let same = "func same(p)\n o = p.in\n return o\n";
    stays(&format!(
        "{same}func main()\n s = get\n p.in = o1\n -> 1\n -> 2 3\n o = same p\n r = o.name\n log r\n o.name = s\n -> 1\n x = 0"
    ));
}

/// Two parameters can be one object.
#[test]
fn two_names_that_only_the_caller_knows() {
    let two = |body: &str| format!("func two(o, p)\n s = get\n {body}\nfunc main()\n two o o");
    stays(&two("o.name = 0\n p.name = s\n r = o.name\n log r"));
    stays(&two("o.name = s\n r = p.name\n log r\n o.name = 0"));
    let load = "func load(p)\n s = get\n o = p.in\n o.name = s\n";
    stays(&format!(
        "{load}func handle(p, o)\n o.name = 0\n load p\n r = o.name\n log r\nfunc main()\n p.in = o\n handle p o"
    ));
}

/// The code after a recovered panic runs when only a part of the block ran.
#[test]
fn a_block_that_a_panic_leaves() {
    let mask = |next: &str| {
        format!(
            "func boom()\n x = 0\nfunc mask(o)\n boom\n o.name = 0\n -> {next}\n x = 0\nfunc main()\n s = get\n o.name = s\n mask o\n r = o.name\n log r"
        )
    };
    gone(&mask("1"));
    stays(&mask("1 1"));
}

/// Code that a call leaves behind writes after the call returned.
#[test]
fn a_write_after_the_call_returned() {
    let load = "func load(o)\n s = get\n o.name = s\nfunc start(o)\n go load o\n";
    gone(&format!(
        "{load}func main()\n load o\n o.name = 0\n r = o.name\n log r"
    ));
    stays(&format!(
        "{load}func main()\n start o\n o.name = 0\n r = o.name\n log r"
    ));
}

/// A function gives the whole object a new value, or the old value again.
#[test]
fn a_function_that_writes_the_whole_object() {
    let reload = "func reload(p)\n s = get\n o.name = s\n v.in = o\n p = v\n";
    stays(&format!(
        "{reload}func main()\n o = p.in\n reload p\n o.name = 0\n o1 = p.in\n r = o1.name\n log r"
    ));
    let main = "func main()\n s = get\n o.name = s\n fill o\n r = o.name\n log r";
    stays(&format!(
        "func fill(o)\n v = o\n v.other = 0\n o = v\n{main}"
    ));
    gone(&format!("func fill(o)\n v.other = 0\n o = v\n{main}"));
}

/// `p := &o.name`: the steps that take the address stand at the first use, but
/// the address can be used at other places too.
#[test]
fn a_store_before_an_address() {
    stays("func main()\n s = get\n o.name = s\n -> 1 2\n o.name = 0\n a = o.name\n o.name = a\n -> 3\n log a\n -> 3\n x = 0");
    // a struct has no such steps: this is a copy of the old value
    stays("func main()\n s = get\n v.x = s\n o.part = v\n v1 = o.part\n o.part = v1\n v2.x = 0\n o.part = v2\n log v1");
}

/// `set(&o.name, s)`: the call writes the place through its address.
#[test]
fn a_store_through_an_address() {
    let set = "func set(c, s)\n c.* = s\n";
    let call = " c = &o.name\n s = get\n set c s\n";
    stays(&format!("{set}func main()\n{call} r = o.name\n log r"));
    stays(&format!(
        "{set}func main()\n -> 1\n -> 2 3\n{call} r = o.name\n log r\n -> 1\n x = 0"
    ));
    gone(&format!(
        "{set}func main()\n{call} o.name = 0\n r = o.name\n log r"
    ));
}

/// `func (c Config) Redacted() Config { c.DB.Password = ""; return c }`: the
/// part lies inside the copy. Behind a pointer it can have a second name.
#[test]
fn a_part_that_lies_inside_the_copy() {
    let main = "func main()\n s = get\n o.name = s\n p = &v.part\n p.name = s\n v2 = mask v o\n p2 = &v2.part\n r = p2.name\n log r";
    gone(&format!(
        "func mask(v, o)\n p = &v.part\n p.name = 0\n return v\n{main}"
    ));
    gone(&format!(
        "func mask(v, o)\n p = &v.part\n s = o.name\n p.name = 0\n o.name = s\n return v\n{main}"
    ));
    stays(&format!(
        "func mask(v, o)\n p = &v.part\n p.other = 0\n return v\n{main}"
    ));
    stays(
        "func mask(v, o)\n p = v.in\n s = o.name\n p.name = 0\n o.name = s\n return v\n\
         func main()\n s = get\n o.name = s\n v.in = o\n v2 = mask v o\n p2 = v2.in\n r = p2.name\n log r",
    );
    // the same without a call
    gone("func main()\n s = get\n p = &v.part\n p.name = s\n v2 = v\n p2 = &v2.part\n p2.name = 0\n log v2");
    stays("func main()\n s = get\n p = &v.part\n p.name = s\n v2 = v\n p2 = &v2.part\n p2.name = 0\n log v");
}

/// `old := o.list; o.list = nil; return old`: the object is no part of `o` any
/// more.
#[test]
fn a_function_that_takes_an_object_out() {
    let drain = "func take(o)\n p = o.in\n o.in = 0\n return p\n";
    let look = "func take(o)\n p = o.in\n o.in = 0\n o.in = p\n return p\n";
    let part = "func take(o)\n -> 1 2\n o.in = 0\n -> 2\n p = o.in\n return p\n";
    let again = "func main()\n s = get\n p.name = s\n o.in = p\n p1 = take o\n p2 = take o\n r = p2.name\n log r";
    let write = "func main()\n p.x = 0\n o.in = p\n p1 = take o\n s = get\n p1.name = s\n p2 = o.in\n r = p2.name\n log r";
    // a function value sees the old object before the field gets a new value
    let shows = "func take(o, f)\n p = o.in\n r = p.name\n f r\n o.in = 0\n return p\n";
    gone(&format!("{shows}{}", again.replace("take o", "take o f")));
    for main in [again, write] {
        gone(&format!("{drain}{main}"));
        stays(&format!("{look}{main}"));
        stays(&format!("{part}{main}"));
    }
}

/// Two pointers of the caller can lead to one text.
#[test]
fn two_addresses_that_only_the_caller_knows() {
    let both = "func both(c1, c2)\n s = get\n c1.* = 0\n c2.* = s\n r = c1.*\n log r\n";
    stays(&format!("{both}func main()\n both c c"));
    let field = "func field(o, c)\n s = get\n o.name = 0\n c.* = s\n r = o.name\n log r\n";
    stays(&format!("{field}func main()\n c = &o.name\n field o c"));
}

/// The object that a call gives gets its data later, from the code that the
/// call left behind.
#[test]
fn an_object_that_running_code_fills() {
    let load = "func load(o)\n s = get\n o.name = s\n";
    let main = "func main()\n o = make\n o.name = 0\n r = o.name\n log r";
    gone(&format!("{load}func make()\n load o\n return o\n{main}"));
    stays(&format!("{load}func make()\n go load o\n return o\n{main}"));
}

/// `log(t); t.name = secret`
#[test]
fn a_value_that_comes_too_late() {
    let show = "func show(o)\n r = o.name\n log r\nfunc start(o)\n go show o\n";
    gone(&format!(
        "{show}func main()\n s = get\n show o\n o.name = s"
    ));
    stays(&format!(
        "{show}func main()\n s = get\n o.name = s\n show o"
    ));
    stays(&format!(
        "{show}func main()\n s = get\n start o\n o.name = s"
    ));
    let round = |show: &str| {
        format!("func main()\n -> 1\n -> 2 3\n s = get\n o.name = 0\n {show} o\n o.name = s\n -> 1\n x = 0")
    };
    gone(&format!("{show}{}", round("show")));
    stays(&format!("{show}{}", round("start")));
    stays(&format!(
        "{show}func main()\n s = get\n -> 1\n -> 2 3\n show o\n o.name = s\n -> 1\n x = 0"
    ));
    let keep = "func keep(p, o)\n p.in = o\n";
    stays(&format!(
        "{keep}func main()\n s = get\n keep p o\n o.name = s\n o1 = p.in\n r = o1.name\n log r"
    ));
}

/// `r := t.name; t.name = secret; log(r)`: a text does not change after the
/// program read it.
#[test]
fn a_text_that_is_read_before() {
    gone("func main(o)\n s = get\n r = o.name\n o.name = s\n log r");
    stays("func main(o)\n s = get\n o.name = s\n r = o.name\n log r");
    stays("func main(o)\n s = get\n p = o\n o.name = s\n r = p.name\n log r");
    // the next round
    stays("func main(o)\n s = get\n -> 1\n r = o.name\n log r\n o.name = s\n -> 1 2\n x = 0");
    // a copy of a struct has its own texts, and the same objects behind its
    // pointers
    gone("func main(o)\n s = get\n v = o\n o.name = s\n r = v.name\n log r");
    stays(
        "func main(o)\n s = get\n v = o\n p = o.in\n p.name = s\n p1 = v.in\n r = p1.name\n log r",
    );
}

/// Other code can run an entry point again with the same receiver. It then reads
/// what the last run left there. The other objects of a run are new ones.
#[test]
fn an_object_that_the_next_run_gets() {
    let late = |o: &str| format!("func main({o})\n s = get\n r = o.name\n log r\n o.name = s");
    stays(&late("self o"));
    gone(&late("o"));
    // an object that the receiver holds
    stays("func main(self o)\n s = get\n p = o.in\n r = p.name\n log r\n p.name = s");
    // each run gives the place a new value before it reads it
    gone("func main(self o)\n s = get\n o.name = 0\n r = o.name\n log r\n o.name = s");
}

/// A function logs the old name and writes the new one after that.
#[test]
fn a_function_that_reads_before_it_writes() {
    let swap = "func swap(o, s)\n r = o.name\n log r\n o.name = s\n";
    gone(&format!("{swap}func main(o)\n s = get\n swap o s"));
    gone(&format!(
        "{swap}func main()\n s = get\n p.in = o\n o1 = p.in\n swap o1 s"
    ));
    // the next call, or the next round, reads what it wrote
    stays(&format!(
        "{swap}func main(p)\n s = get\n o = p.in\n swap o s\n o1 = p.in\n swap o1 0"
    ));
    stays(&format!(
        "{swap}func main(o)\n s = get\n -> 1\n swap o s\n -> 1 2\n x = 0"
    ));
    // only the caller knows that the object has two names in the function
    let both = "func both(o, p, s)\n o.name = 0\n p.name = s\n r = o.name\n log r\n";
    never(&format!("{both}func main(o, p)\n s = get\n both o p s"));
    stays(&format!("{both}func main(o)\n s = get\n both o o s"));
    stays(&format!(
        "{both}func main(p)\n s = get\n o = p.in\n o1 = p.in\n both o o1 s"
    ));
}

/// `c := *u; c.Name = ""; return &c`: the function makes the object that it gives
/// back, also when the object gets its first value as a whole.
#[test]
fn a_function_that_masks_a_copy() {
    let main = "func main()\n s = get\n o.name = s\n";
    let mask = "func mask(o)\n v = o\n p = v\n p.name = 0\n return p\n";
    gone(&format!("{mask}{main} p = mask o\n r = p.name\n log r"));
    stays(&format!("{mask}{main} p = mask o\n r = o.name\n log r"));
    // the copy comes from another function
    let clone = "func copy(o)\n v = o\n p = v\n return p\n";
    let mask = "func mask(o)\n p = copy o\n p.name = 0\n return p\n";
    let program = format!("{clone}{mask}{main}");
    gone(&format!("{program} p = mask o\n r = p.name\n log r"));
    stays(&format!("{program} p = copy o\n r = p.name\n log r"));
    // the pointer is the object of the caller
    let same = "func same(o)\n p = o\n return p\n";
    stays(&format!(
        "{same}{main} p = same o\n o.name = 0\n p.name = s\n r = o.name\n log r"
    ));
}

/// `f(o.name, o.fill())`: the language does not say if the program reads the
/// name before or after the call, so the frontend states the read twice.
#[test]
fn a_read_that_stands_twice() {
    let read = "r = o.name\n";
    stays(&format!(
        "func main(o)\n s = get\n {read} t = r\n o.name = s\n {read} log t"
    ));
    gone(&format!(
        "func main(o)\n s = get\n {read} t = r\n {read} o.name = s\n log t"
    ));
    let read = "v = o\n";
    stays(&format!(
        "func main(o)\n s = get\n {read} v1 = v\n o.name = s\n {read} t = v1.name\n log t"
    ));
}

/// `f(nil)`: there is no object that the call can write into.
#[test]
fn a_nil_is_no_object() {
    let put = "func put(o, s)\n o.name = s\nfunc show(o)\n r = o.name\n log r\n";
    never(&format!(
        "{put}func main()\n s = get\n put nil s\n show nil"
    ));
    stays(&format!("{put}func main()\n s = get\n put o s\n show o"));
}

/// A library makes a new object with the same values. A write into one of the two
/// objects does not change the other one.
#[test]
fn a_clone_of_an_object() {
    let main = "func main(o)\n s = get\n o.name = s\n";
    let read = "r = p.name\n log r";
    stays(&format!("{main} p = clone o\n {read}"));
    stays(&format!("{main} p = clone o\n o.name = 0\n {read}"));
    gone(&format!("{main} p = clone o\n p.name = 0\n {read}"));
    // a function gives the clone back without a field
    let mask = "func mask(o)\n p = clone o\n p.name = 0\n return p\n";
    gone(&format!("{mask}{main} p = mask o\n {read}"));
    stays(&format!("{mask}{main} p = mask o\n r = o.name\n log r"));
    // also what lies behind the pointers is new
    let deep = "func main(o)\n s = get\n p = clone o\n p1 = p.in\n o1 = o.in\n";
    never(&format!("{deep} p1.name = s\n r = o1.name\n log r"));
    gone(&format!("{deep} o1.name = s\n r = p1.name\n log r"));
    stays(&format!(
        "{deep} p1.name = s\n p2 = p.in\n r = p2.name\n log r"
    ));
}

/// Each message that a stream gives is a new object.
#[test]
fn a_message_from_a_stream() {
    stays("func main(p)\n o = recv p\n s = o.body\n log s");
    gone("func main(p)\n o = recv p\n o.body = 0\n s = o.body\n log s");
    let two = "func main(p)\n o = recv p\n o.body = 0\n o1 = recv p\n";
    gone(&format!("{two} s = o.body\n log s"));
    stays(&format!("{two} s = o1.body\n log s"));
    stays("func main(p)\n -> 1\n o = recv p\n s = o.body\n log s\n o.body = 0\n -> 1 2\n x = 0");
}

/// A field that is a start holds an object. A place of this object that gets a
/// new value brings nothing from outside, also when the program reads the field
/// again: `req.Msg.Name = ""; log(req.Msg.Name)`.
#[test]
fn a_place_below_a_start() {
    let main = "func main(o)\n p = o.body\n";
    let read = "p1 = o.body\n r = p1.name\n log r";
    gone(&format!("{main} p.name = 0\n {read}"));
    stays(&format!("{main} p.other = 0\n {read}"));
    stays(&format!("{main} -> 1 2\n p.name = 0\n -> 2\n {read}"));
    stays(&format!("{main} p.name = 0\n p2 = o.body\n log p2"));
    gone(&format!(
        "{main} o1 = p.in\n o1.name = 0\n p1 = o.body\n o2 = p1.in\n r = o2.name\n log r"
    ));
}

/// A library fills an object, and nobody says which field gets what. A field
/// that gets a new value after that holds nothing of it, also when the object
/// goes on: as a copy, as a result, or into another function.
#[test]
fn a_field_of_a_filled_object() {
    let main = |rest: &str| format!("func main()\n fill o\n o.name = 0\n {rest}");
    let old = "r = o1.name\n log r";
    let other = "r = o1.other\n log r";
    for copy in ["o1 = o", "v = o\n o1 = v", "v = o\n v1 = v\n o1 = v1"] {
        gone(&main(&format!("{copy}\n {old}")));
        stays(&main(&format!("{copy}\n {other}")));
        stays(&main(&format!("{copy}\n log o1")));
    }
    let read = "func read(o1)\n r = o1.name\n log r\n";
    gone(&format!("{read}{}", main("read o")));
    stays(&format!(
        "{}{}",
        read.replace("name", "other"),
        main("read o")
    ));
    // the field gets its value after the copy, or only sometimes
    stays("func main()\n fill o\n v = o\n o.name = 0\n r = v.name\n log r");
    stays("func main()\n fill o\n -> 1 2\n o.name = 0\n -> 2\n v = o\n r = v.name\n log r");
    // the library fills the object again
    stays(&main("fill o\n v = o\n r = v.name\n log r"));
    // the old value comes back through another pointer
    stays("func main()\n fill o\n s = o.name\n p = o\n o.name = 0\n p.name = s\n v = o\n r = v.name\n log r");
}

/// The frontend gives a struct variable a new version when a field gets a new
/// value.
#[test]
fn a_new_version_of_a_filled_struct() {
    let make = "func make()\n fill o\n v = o\n return v\n";
    let main = |rest: &str| format!("{make}func main()\n v = make\n {rest}");
    let mask = "v1.name = 0\n v1 = v but name";
    gone(&main(&format!("{mask}\n r = v1.name\n log r")));
    stays(&main(&format!("{mask}\n r = v1.other\n log r")));
    stays(&main(&format!("{mask}\n r = v.name\n log r")));
    stays(&main(&format!("{mask}\n log v1")));
    gone(&main(&format!(
        "{mask}\n v2.b = 0\n v2 = v1 but b\n r = v2.name\n log r"
    )));
    gone(&main(&format!(
        "{mask}\n v2.b = 0\n v2 = v1 but b\n r = v2.b\n log r"
    )));
    stays(&main(&format!(
        "{mask}\n v2.b = 0\n v2 = v1 but b\n r = v2.c\n log r"
    )));
    // two ways meet, and each one has another new field
    let ways = |field: &str| {
        main(&format!(
            "-> 1 2\n v1.name = 0\n v1 = v but name\n v3 = v1\n -> 3\n v2.b = 0\n v2 = v but b\n v2.c = 0\n v3 = v2\n -> 3\n r = v3.{field}\n log r"
        ))
    };
    stays(&ways("name"));
    stays(&ways("b"));
    stays(&ways("other"));
    let both = main(
        "-> 1 2\n v1.name = 0\n v1 = v but name\n v3 = v1\n -> 3\n v2.name = 0\n v2 = v but name\n v3 = v2\n -> 3\n r = v3.name\n log r",
    );
    gone(&both);
}

/// `func (l login) masked() login { l.Token = ""; return l }`
#[test]
fn a_function_that_gives_a_struct_back_without_a_field() {
    let main = |rest: &str| format!("func main()\n fill o\n v = o\n v2 = mask v\n {rest}");
    let mask = "func mask(v)\n v1.name = 0\n v1 = v but name\n return v1\n";
    let cell = "func mask(v)\n o = v\n o.name = 0\n v1 = o\n return v1\n";
    let sometimes = "func mask(v)\n o = v\n -> 1 2\n o.name = 0\n -> 2\n v1 = o\n return v1\n";
    for f in [mask, cell] {
        gone(&format!("{f}{}", main("r = v2.name\n log r")));
        stays(&format!("{f}{}", main("r = v2.other\n log r")));
        stays(&format!("{f}{}", main("r = v.name\n log r")));
        stays(&format!("{f}{}", main("log v2")));
    }
    stays(&format!("{sometimes}{}", main("r = v2.name\n log r")));
    // a struct inside the struct
    let part = "func mask(v)\n o = v\n p = &o.part\n p.name = 0\n v1 = o\n return v1\n";
    gone(&format!(
        "{part}{}",
        main("p2 = &v2.part\n r = p2.name\n log r")
    ));
    stays(&format!(
        "{part}{}",
        main("p2 = &v2.part\n r = p2.other\n log r")
    ));
    stays(&format!("{part}{}", main("r = v2.name\n log r")));
}

/// `strings.Map(unicode.ToLower, s)`: a function that calls the function which
/// it gets leaves no running code behind when this one leaves none.
#[test]
fn a_function_that_calls_what_it_gets() {
    let each = "func each(f)\n f\nfunc each2(f)\n each f\n";
    let main = |calls: &str| {
        format!("func main()\n s = get\n o = conv s\n o.name = 0\n r = o.name\n log r\n{calls}")
    };
    let conv = |body: &str| {
        format!("{each}func empty()\n x = 0\nfunc conv(s)\n {body}\n o.name = s\n return o\n")
    };
    for body in ["each empty", "each2 empty", "empty"] {
        gone(&format!("{}{}", conv(body), main("")));
    }
    // code that runs on can write into the object later
    let load = "func load(o)\n s = get\n o.name = s\n";
    let with = |start: &str| {
        format!("{load}func run(o, f)\n f o\nfunc start(o)\n go load o\n{start}func main()\n o = make\n o.name = 0\n r = o.name\n log r")
    };
    gone(&with("func make()\n run o load\n return o\n"));
    stays(&with("func make()\n run o start\n return o\n"));
    stays(&with(
        "func later(o, f)\n go f o\nfunc make()\n later o load\n return o\n",
    ));
    // the function comes from the caller of the caller
    stays(&with(
        "func mid(o, f)\n run o f\nfunc make()\n mid o start\n return o\n",
    ));
    gone(&with(
        "func mid(o, f)\n run o f\nfunc make()\n mid o load\n return o\n",
    ));
}

/// `safe := *c; safe.Part.Street = ""; safe.Name = ""` for an object that a
/// function made with the help of a function value.
#[test]
fn a_masked_copy_of_a_made_object() {
    let conv = "func empty()\n x = 0\nfunc each(f)\n f\nfunc conv(s)\n each empty\n o.name = s\n p = &o.part\n p.city = s\n p.street = s\n return o\n";
    let main =
        |rest: &str| format!("{conv}func main()\n s = get\n o = conv s\n v = o\n o2 = v\n {rest}");
    let street = "p = &o2.part\n p.street = 0";
    let name = "r = o2.name\n log r";
    gone(&main(&format!("{street}\n o2.name = 0\n {name}")));
    gone(&main(&format!("o2.name = 0\n {street}\n {name}")));
    gone(&main(&format!("{street}\n r = p.street\n log r")));
    stays(&main(&format!("{street}\n r = p.city\n log r")));
    stays(&main(&format!("{street}\n {name}\n o2.name = 0")));
    stays(&main(&format!(
        "{street}\n o2.name = 0\n r = o.name\n log r"
    )));
    stays(&main(&format!(
        "{street}\n -> 1 2\n o2.name = 0\n -> 2\n {name}"
    )));
    stays(&main(&format!(
        "o1 = o2\n t = o2.name\n {street}\n o2.name = 0\n o1.name = t\n {name}"
    )));
    // the inner struct comes back as a whole
    stays(&main(&format!(
        "{street}\n v3 = o.part\n o2.part = v3\n p1 = &o2.part\n r = p1.street\n log r"
    )));
    // in a loop the reader of the first round sees the old value
    stays(&main(&format!(
        "-> 1\n {name}\n {street}\n o2.name = 0\n -> 1 2\n x = 0"
    )));
    gone(&main(&format!(
        "-> 1\n {street}\n o2.name = 0\n {name}\n -> 1 2\n x = 0"
    )));
}

/// The copy has the same pointer: a write behind it changes both objects.
#[test]
fn a_pointer_in_a_copy() {
    let main = |rest: &str| {
        format!("func main()\n s = get\n p.x = 0\n o.in = p\n v = o\n o2 = v\n p2 = o2.in\n p2.name = s\n {rest}")
    };
    stays(&main("p3 = o.in\n r = p3.name\n log r"));
    stays(&main("o2.name = 0\n p3 = o.in\n r = p3.name\n log r"));
}

/// A place can hold the object of an earlier call. The function that makes the
/// calls has no step of its own, and the guess of the route names the call.
#[test]
fn the_guess_names_the_call_that_fills_a_place() {
    let p = program(
        "func keep(o, p)\n o.in = p\n\
         func swap(o, p)\n -> 1 2\n o.in = p\n -> 2\n x = 0\n\
         func fill(o)\n p = o.in\n s = get\n p.name = s\n\
         func show(p)\n r = p.name\n log r\n\
         func main(o, p1, p2)\n keep o p1\n swap o p2\n fill o\n show p1",
    );
    assert!(p.funcs.last().unwrap().flow.steps.is_empty());
    let found = solve(&p, true);
    let guesses: Vec<&String> = found.iter().flat_map(|f| &f.guesses).collect();
    assert_eq!(
        guesses,
        ["object: a call in main fills a place that holds several objects in turn (line 0)"]
    );
}

/// `j := decode(r); j.Token = ""; return j` with a pointer: what the library
/// makes from the argument is no object of the caller.
#[test]
fn a_function_that_gives_a_new_object_back_without_a_field() {
    let program = |body: &str, reader: &str| {
        format!("func dec(s)\n decode s o\n return o\nfunc clean(s)\n o = dec s\n {body}\n return o\nfunc main()\n s = get\n o = clean s\n {reader}")
    };
    let name = "r = o.name\n log r";
    gone(&program("o.name = 0", name));
    stays(&program("o.name = 0", "r = o.other\n log r"));
    stays(&program("o.name = 0", "log o"));
    stays(&program("o.other = 0", name));
    stays(&program("-> 1 2\n o.name = 0\n -> 2\n x = 0", name));
    stays(&program("o.name = 0\n decode s o", name));
    stays(&program(
        "t = o.name\n p = o\n o.name = 0\n p.name = t",
        name,
    ));
    stays(&program("o.name = 0", "decode s o\n r = o.name\n log r"));
    // two arguments can be one object
    stays("func both(s, o, p)\n decode s v\n t = v.name\n o.name = 0\n p.name = t\n r = o.name\n log r\nfunc main()\n s = get\n both s o o");
}

/// A field of a message is a start, because messages come from outside. A
/// message that the program makes does not, and neither does a field with a new
/// value.
#[test]
fn a_message_that_the_program_makes() {
    let read = "s = o.body\n log s";
    // the function gets the message
    stays(&format!("func main(o)\n {read}"));
    // it makes the message, with this field or with another one
    gone(&format!("func main()\n o.body = 0\n {read}"));
    gone(&format!("func main()\n o.name = 0\n {read}"));
    // a library makes it, and a rule says what is in the field
    gone(&format!("func main()\n o = wrap 0\n o.name = 0\n {read}"));
    // a function of a library or of the program gets the message after that: what
    // the library does with it is not known
    let fill = "func fill(o, r)\n o.body = r\n";
    let look = "func look(o)\n r = o.name\n";
    stays(&format!("func main()\n o.body = 0\n other o\n {read}"));
    // it can write into this message only when it got the message
    gone(&format!("func main(p)\n o.body = 0\n other p\n {read}"));
    stays(&format!(
        "func main(p)\n o.body = 0\n p.in = o\n other p\n {read}"
    ));
    gone(&format!("{look}func main()\n o.body = 0\n look o\n {read}"));
    gone(&format!(
        "{fill}func main(r)\n o.body = 0\n fill o r\n {read}"
    ));
    // a new value: always, or only on one way
    gone(&format!("func main(o)\n o.body = 0\n {read}"));
    stays(&format!(
        "func main(o)\n -> 1 2\n o.body = 0\n -> 2\n {read}"
    ));
    // the new value is made from the old one
    stays("func main(o)\n s = o.body\n o.body = s\n r = o.body\n log r");
    // it makes the object, and copies a message from outside into it
    stays(&format!("func main(v)\n o = v\n {read}"));
    stays(&format!("func main(v)\n o = wrap 0\n o = v\n {read}"));
    gone(&format!("func main(v)\n o = v\n o.body = 0\n {read}"));
    // another message of the caller can be the same object
    stays(&format!(
        "func main(o, p, r)\n o.body = 0\n p.body = r\n {read}"
    ));
    // the next version of the message, without the field
    gone(&format!(
        "func main()\n o1.name = 0\n o.body = 0\n o = o1 but body\n {read}"
    ));
    stays(&format!(
        "func main(o1)\n o.name = 0\n o = o1 but name\n {read}"
    ));
}

/// The same for a method that gives a part of the message.
#[test]
fn a_getter_of_a_message_that_the_program_makes() {
    let read = "s = text o\n log s";
    stays(&format!("func main(o)\n {read}"));
    gone(&format!("func main()\n o = wrap 0\n {read}"));
    gone(&format!("func main()\n o.name = 0\n {read}"));
    let make = "func make()\n o = wrap 0\n return o\n";
    gone(&format!("{make}func main()\n o = make\n {read}"));
    stays(&format!("func main()\n o = wrap 0\n other o\n {read}"));
    stays(&format!("func main(p)\n o = p.in\n {read}"));
    // what the program puts into the message still comes out
    let both = "func main()\n s = get\n o = wrap s\n r = o.body\n log r";
    assert_eq!(findings(program(both)), (2, 1));
}

#[test]
fn only_a_method_is_a_getter() {
    let error = |row: &str| {
        let mut p = Program::new();
        let text = format!("kinds = [\"remote\"]\n[[source]]\ngetter = true\n{row}");
        Catalog::parse(&text, &mut p).err().unwrap_or_default()
    };
    let out = "out = \"Return(0)\"";
    assert_eq!(error(&format!("callee = \"(T).Text\"\n{out}")), "");
    assert!(error(&format!("callee = \"src.Get\"\n{out}")).contains("is for a method"));
    assert!(error("field = \"T#text\"").contains("is for a row with `callee`"));
}

/// Other code can write into a message of the program when it has the message.
#[test]
fn a_message_that_other_code_gets() {
    let read = "s = o.body\n log s";
    // the function gives it to a function that only fills it
    let fill = "func fill(o, r)\n o.body = r\nfunc pass(o, r)\n fill o r\n";
    gone(&format!(
        "{fill}func main(r)\n o.body = 0\n pass o r\n {read}"
    ));
    // or to a function that puts it into another object
    let keep = "func keep(p, o)\n p.in = o\nfunc pass(p, o)\n keep p o\n";
    stays(&format!(
        "{keep}func main(p)\n o.body = 0\n pass p o\n {read}"
    ));
    gone(&format!(
        "{keep}func main(p)\n o.body = 0\n {read}\n pass p o"
    ));
    // or to a function that calls a library with it
    let load = "func load(o)\n other o\n";
    stays(&format!("{load}func main()\n o.body = 0\n load o\n {read}"));
    // a library gets what stands for the message, or only a part of it
    let main = "func main()\n o.body = 0\n";
    stays(&format!("{main} p = view o\n other p\n {read}"));
    gone(&format!("{main} p = head o\n other p\n {read}"));
    // a function of the program makes the message
    let make = "func make(r)\n o.body = r\n return o\n";
    gone(&format!("{make}func main(r)\n o = make r\n {read}"));
    let make = "func make(p)\n o = p.in\n return o\n";
    stays(&format!("{make}func main(p)\n o = make p\n {read}"));
}
