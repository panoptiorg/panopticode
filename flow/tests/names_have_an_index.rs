//! The program finds a function by its iid and a package variable by its name.

use flow::ir::Program;

#[test]
fn a_function_is_found_by_its_iid() {
    let mut p = Program::new();
    let ids = ["pkg.b", "pkg.a", "pkg.c"].map(|n| p.declare(n));
    p.seal();
    let iids = ids.map(|f| p.funcs[f as usize].iid.clone());
    assert_eq!(iids.each_ref().map(|n| p.func_by_iid(n)), ids.map(Some));
    let none = [
        "".to_string(),
        format!("{}x", iids[1]),
        iids[1][..iids[1].len() - 1].to_string(),
    ];
    assert_eq!(none.map(|n| p.func_by_iid(&n)), [None; 3]);
}

/// Two functions with one iid: the first one counts, in any order of the rest.
#[test]
fn of_two_functions_with_one_iid_the_first_counts() {
    let mut p = Program::new();
    let [_, first, _, second] = ["z", "x", "y", "w"].map(|n| p.declare(n));
    let iid = p.funcs[first as usize].iid.clone();
    p.funcs[second as usize].iid = iid.clone();
    p.seal();
    assert_eq!(p.func_by_iid(&iid), Some(first));
}

#[test]
fn a_package_variable_has_one_index() {
    let mut p = Program::new();
    let ids = ["pkg.b", "pkg.a", "pkg.b"].map(|n| p.symbol(n));
    assert_eq!(ids[0], ids[2]);
    assert_eq!(p.symbol_id("pkg.a"), Some(ids[1]));
    assert_eq!(p.symbol_id("pkg.c"), None);
    assert_eq!(p.symbols[ids[1] as usize], "pkg.a");
}
