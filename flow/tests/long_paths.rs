//! How long a path into an object can be: complete in a deep message, short
//! in an object that can hold itself.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "f.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;

/// The tiers of the findings when the source goes in at `put` and the sink
/// reads at `get`.
fn tiers(put: &[&str], get: &[&str], long: bool) -> Vec<u8> {
    set_long_paths(long);
    let mut p = Program::new();
    let mut content = |name: &str| match name {
        "[]" => Content::element(),
        name => p.field(name),
    };
    let put: Vec<Content> = put.iter().map(|x| content(x)).collect();
    let get: Vec<Content> = get.iter().map(|x| content(x)).collect();
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let get_secret = p.extern_callee("src.Get");
    let mut value = b
        .call(Disp::Static, static_call(get_secret), false, &[], &[S])
        .1[0];
    for c in put.iter().rev() {
        let object = b.local(P);
        b.store(value, *c, object);
        value = object;
    }
    for (i, c) in get.iter().enumerate() {
        let part = b.local(if i + 1 == get.len() { S } else { P });
        b.load(value, *c, part);
        value = part;
    }
    let log = p.extern_callee("f.Do");
    b.call(Disp::Static, static_call(log), false, &[value], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    s.findings().iter().map(|f| f.tier).collect()
}

#[test]
fn a_deep_message_has_complete_paths() {
    let order = ["order", "items", "[]", "seller", "contacts", "[]", "phone"];
    let color = ["order", "items", "[]", "seller", "contacts", "[]", "color"];
    assert_eq!(tiers(&order, &order, true), [1]);
    assert!(tiers(&order, &color, true).is_empty());
    assert_eq!(tiers(&order, &order, false), [2]);
    assert_eq!(
        tiers(&order, &color, false),
        [2],
        "a short path cannot tell the two parts"
    );
}

#[test]
fn an_object_that_holds_itself_has_short_paths() {
    let near = ["next", "next", "next", "name"];
    let far = ["next", "next", "next", "next", "name"];
    let other = ["next", "next", "next", "next", "color"];
    assert_eq!(tiers(&near, &near, true), [1]);
    assert_eq!(
        tiers(&far, &far, true),
        [2],
        "the path is cut, with a guess"
    );
    assert_eq!(tiers(&far, &other, true), [2]);
}

/// All lists of up to `n` items of three fields and one list element.
fn lists(n: usize) -> Vec<Vec<Content>> {
    let items = [
        Content::field(1),
        Content::field(2),
        Content::field(3),
        Content::element(),
    ];
    let mut all = vec![Vec::new()];
    let mut last = all.clone();
    for _ in 0..n {
        last = last
            .iter()
            .flat_map(|l| items.iter().map(move |c| [&l[..], &[*c]].concat()))
            .collect();
        all.extend(last.iter().cloned());
    }
    all
}

#[test]
fn each_part_of_a_path_that_fits_fits_too() {
    set_long_paths(true);
    for l in lists(7) {
        let n = fitting(&l);
        assert!(
            (0..n).all(|i| fitting(&l[i..n]) == n - i),
            "{l:?} keeps {n}"
        );
    }
}

#[test]
fn the_order_in_which_paths_are_put_together_does_not_matter() {
    set_long_paths(true);
    let path = |l: &[Content]| Path::from_items(l, false).0;
    for l in lists(6) {
        for i in 0..l.len() {
            for j in i..l.len() {
                let (a, b, c) = (path(&l[..i]), path(&l[i..j]), path(&l[j..]));
                assert_eq!(
                    a.concat(b).0.concat(c).0,
                    a.concat(b.concat(c).0).0,
                    "{l:?} at {i} and {j}"
                );
            }
        }
    }
}

/// A path that was cut meets no path that goes on below the cut.
#[test]
fn a_cut_path_decides_what_it_meets() {
    set_long_paths(true);
    let all: Vec<_> = lists(6).into_iter().map(|l| (fitting(&l), l)).collect();
    let fit: std::collections::BTreeSet<&[Content]> = all
        .iter()
        .filter(|(n, l)| *n == l.len())
        .map(|(_, l)| &l[..])
        .collect();
    for (n, l) in all.iter().filter(|(n, l)| *n < l.len()) {
        let below = |c: &Content| fit.contains(&[&l[..*n], &[*c]].concat()[..]);
        assert!(
            !l.iter().any(below),
            "{l:?} is cut after {n} items, and a path goes on there"
        );
    }
}
