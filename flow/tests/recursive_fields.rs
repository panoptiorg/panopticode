//! A field that leads back to the type of its object (`loops` in the facts):
//! a path goes through one such field only.

mod small;
use flow::algebra::Content;
use small::*;

/// ```ts
/// const node = {}; node.<written> = src.Get(); one.Do(node.<read>)
/// ```
fn found(loops: bool, written: [&str; 3], read: [&str; 3]) -> bool {
    let p = main_of(|p, b| {
        let paths: [Vec<Content>; 2] =
            [written, read].map(|path| path.map(|n| part(p, n)).to_vec());
        for name in ["next", "parent"] {
            let field = part(p, name);
            p.fields[field.payload() as usize].loops = loops;
        }
        let node = b.local(P);
        let mut value = data(p, b);
        for field in paths[0].iter().rev().take(2) {
            let object = b.local(P);
            b.store(value, *field, object);
            value = object;
        }
        b.store(value, paths[0][0], node);
        let mut at = node;
        for field in &paths[1] {
            let next = b.local(ANY);
            b.load(at, *field, next);
            at = next;
        }
        show(p, b, "one.Do", at);
    });
    ends(&p, "") == ["one"]
}

#[test]
fn a_path_ends_before_the_second_field_that_loops() {
    let written = ["next", "parent", "name"];
    assert!(found(true, written, written));
    assert!(
        found(true, written, ["next", "parent", "id"]),
        "the path ends at `next`"
    );
    assert!(
        !found(true, written, ["parent", "parent", "name"]),
        "the first field counts"
    );
}

#[test]
fn one_field_that_loops_does_not_cut_a_path() {
    let written = ["next", "user", "name"];
    assert!(found(true, written, written));
    assert!(!found(true, written, ["next", "user", "id"]));
}

#[test]
fn a_field_that_does_not_loop_does_not_cut_a_path() {
    let written = ["next", "parent", "name"];
    assert!(found(false, written, written));
    assert!(!found(false, written, ["next", "parent", "id"]));
}
