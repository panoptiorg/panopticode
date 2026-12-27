//! Which part of a parameter of an entry is its request, and who can see it.

mod small;
use flow::algebra::Content;
use flow::cli::JFinding;
use flow::ir::*;
use small::*;

const NONE: [&str; 0] = [];

/// An entry with one parameter. It shows the values at the paths `shown`.
fn entry(p: &mut Program, shown: &[&[Content]], parts: impl FnOnce(&mut FuncBuilder)) {
    add(p, "handle", |p, b| {
        let c = b.param(0, P);
        b.endpoint("http", &[0]);
        parts(b);
        for (path, sink) in shown.iter().zip(["one.Do", "two.Do"]) {
            let mut at = c;
            for step in *path {
                let next = b.local(ANY);
                b.load(at, *step, next);
                at = next;
            }
            show(p, b, sink, at);
        }
    });
}

#[test]
fn a_parameter_can_have_several_parts_of_the_request() {
    let mut p = Program::new();
    let [params, request, user, id] = ["params", "request", "user", "id"].map(|n| part(&mut p, n));
    let shows = |shown: &[&[Content]]| {
        let mut p = p.clone();
        entry(&mut p, shown, |b| {
            b.request_part(0, &[params]);
            b.request_part(0, &[request]);
        });
        ends(&p, "")
    };
    assert_eq!(shows(&[&[params, id], &[request, id]]), ["one", "two"]);
    assert_eq!(shows(&[&[user, id]]), NONE, "another part of the parameter");
}

#[test]
fn an_entry_without_parts_has_its_request_in_the_whole_parameter() {
    let mut p = Program::new();
    let user = part(&mut p, "user");
    entry(&mut p, &[&[user]], |_| ());
    assert_eq!(ends(&p, ""), ["one"]);
}

/// The part of the request that each finding begins at.
fn starts(found: &[JFinding]) -> Vec<&str> {
    let mut out: Vec<&str> = found.iter().map(|f| f.source.rule.as_str()).collect();
    out.sort();
    out
}

#[test]
fn a_part_with_a_place_on_the_wire_begins_at_the_parameter() {
    let mut p = Program::new();
    let [params, body, id] = ["params", "body", "id"].map(|n| part(&mut p, n));
    let shown = |placed: bool| {
        let mut p = p.clone();
        entry(&mut p, &[&[params, id], &[body, id]], |b| {
            for part in [params, body] {
                match placed {
                    true => b.placed_part(0, &[part]),
                    false => b.request_part(0, &[part]),
                }
            }
        });
        let found = run(&p, "");
        starts(&found)
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    };
    let id_of = |start: &str, part: &str| format!("endpoint http @ {start}fobject%2E{part}");
    let want = ["body", "params"].map(|part| id_of("p0.", part) + ".fobject%2Eid.*");
    assert_eq!(shown(true), want);
    assert_eq!(shown(false), [id_of("", "id.*"), id_of("", "id.*")]);
}

/// Where a rule with the path `rule` starts at an entry with these parts, all
/// with a place on the wire.
fn starts_of(parts: &[&[Content]], rule: &[Content]) -> Vec<Vec<Content>> {
    let mut b = FuncBuilder::new(0, "handle");
    b.param(0, P);
    b.endpoint("http", &[0]);
    parts.iter().for_each(|part| b.placed_part(0, part));
    let mut p = Program::new();
    p.declare("handle");
    b.finish(&mut p);
    let starts = p.funcs[0].endpoints[0].starts(0, &flow::algebra::Path::of(rule));
    starts.iter().map(|s| s.at.items().to_vec()).collect()
}

#[test]
fn a_rule_starts_at_the_parts_that_its_path_meets() {
    let mut p = Program::new();
    let [params, body, id] = ["params", "body", "id"].map(|n| part(&mut p, n));
    let parts: [&[Content]; 2] = [&[params], &[body]];
    assert_eq!(starts_of(&parts, &[]), [[params], [body]], "each part");
    assert_eq!(starts_of(&parts, &[body]), [[body]]);
    assert_eq!(
        starts_of(&parts, &[body, id]),
        [[body, id]],
        "inside a part"
    );
    assert_eq!(
        starts_of(&parts, &[id]),
        [[id]],
        "a part that the facts do not name"
    );
    let deep: [&[Content]; 2] = [&[params, id], &[body]];
    assert_eq!(
        starts_of(&deep, &[body]),
        [[body]],
        "the other part is longer"
    );
}

#[test]
fn a_part_inside_another_part_has_no_start_of_its_own() {
    let mut p = Program::new();
    let [body, id] = ["body", "id"].map(|n| part(&mut p, n));
    assert_eq!(starts_of(&[&[body, id], &[body]], &[]), [[body]]);
}

/// ```ts
/// function handle(req) { return req.id }
/// function main(x) { one.Do(handle(x)) }
/// ```
fn answer_of_an_entry(by_framework: bool) -> Vec<String> {
    let mut p = Program::new();
    let id = part(&mut p, "id");
    let handle = add(&mut p, "handle", |_, b| {
        let (c, r) = (b.param(0, P), b.ret(0, S));
        b.endpoint("http", &[0]);
        b.load(c, id, r);
    });
    let main = add(&mut p, "main", |p, b| {
        let x = b.param(0, P);
        let r = own(b, handle, &[x], &[S])[0];
        show(p, b, "one.Do", r);
    });
    p.funcs[main as usize].flow.sites[0].by_framework = by_framework;
    ends(&p, "")
}

#[test]
fn the_request_of_an_entry_comes_back_to_a_framework_but_not_to_a_caller() {
    assert_eq!(answer_of_an_entry(false), NONE);
    assert_eq!(answer_of_an_entry(true), ["one"]);
}
