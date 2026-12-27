//! Property tests of the row algebra. Seeded, at least `CASES` random cases
//! per law. A failing case is printed in full.

use flow::algebra::*;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

const CASES: usize = 20_000;

fn pool() -> Vec<Content> {
    vec![
        Content::field(1),
        Content::field(2),
        Content::element(),
        Content::map_value(),
        Content::map_value_at(1),
        Content::map_value_at(2),
        Content::map_key(),
        Content::deref(),
        Content::capture(0),
        Content::unknown(),
    ]
}

fn rand_path(rng: &mut StdRng, max_len: usize) -> Path {
    let p = pool();
    let n = rng.gen_range(0..=max_len);
    let items: Vec<Content> = (0..n).map(|_| p[rng.gen_range(0..p.len())]).collect();
    let rest = rng.gen_bool(0.2);
    Path::from_items(&items, rest).0
}

fn rand_weight(rng: &mut StdRng) -> CheapestSet {
    let n = rng.gen_range(0..3);
    let g: Vec<Guess> = (0..n)
        .map(|_| Guess::Untyped(rng.gen_range(0..4)))
        .collect();
    CheapestSet::from_guesses(g)
}

fn rand_groups(rng: &mut StdRng) -> Vec<Group<CheapestSet>> {
    let mut gs = Vec::new();
    let mut used = 0u32;
    for _ in 0..rng.gen_range(1..3) {
        let m = rng.gen_range(1..16u32) & !used;
        used |= m;
        if m != 0 {
            gs.push(Group::new(m, rand_weight(rng)));
        }
    }
    if gs.is_empty() {
        gs.push(Group::new(1, CheapestSet::one()));
    }
    gs
}

fn rand_row(rng: &mut StdRng, from: u32, to: u32, max_len: usize) -> Row<CheapestSet> {
    let in_path = rand_path(rng, max_len);
    let keeps = if in_path.rest() {
        false
    } else {
        rng.gen_bool(0.7)
    };
    Row::new(
        Port::Node(from),
        in_path,
        Port::Node(to),
        rand_path(rng, max_len),
        keeps,
        rand_groups(rng),
    )
}

fn show(r: &Option<Row<CheapestSet>>) -> String {
    match r {
        None => "zero".into(),
        Some(r) => format!(
            "{:?}.{:?} -> {:?}.{:?} keeps={} {:?}",
            r.in_port,
            r.in_path,
            r.out_port,
            r.out_path,
            r.keeps,
            r.groups
                .iter()
                .map(|g| (g.mask, g.w.cheapest().len()))
                .collect::<Vec<_>>()
        ),
    }
}

fn assoc(
    a: &Row<CheapestSet>,
    b: &Row<CheapestSet>,
    c: &Row<CheapestSet>,
) -> (Option<Row<CheapestSet>>, Option<Row<CheapestSet>>) {
    let l = compose(a, b).and_then(|ab| compose(&ab, c));
    let r = compose(b, c).and_then(|bc| compose(a, &bc));
    (l, r)
}

/// Associativity, on paths of one item at most. With at most one item per
/// path and three rows, no path can pass `K`, so no cut happens.
#[test]
fn compose_is_associative() {
    let mut rng = StdRng::seed_from_u64(1);
    let (mut some, mut zero) = (0, 0);
    for case in 0..CASES {
        let a = rand_row(&mut rng, 0, 1, 1);
        let b = rand_row(&mut rng, 1, 2, 1);
        let c = rand_row(&mut rng, 2, 3, 1);
        let (l, r) = assoc(&a, &b, &c);
        if l.is_some() {
            some += 1
        } else {
            zero += 1
        }
        assert!(
            l == r,
            "case {case}\n a = {}\n b = {}\n c = {}\n (ab)c = {}\n a(bc) = {}",
            show(&Some(a.clone())),
            show(&Some(b.clone())),
            show(&Some(c.clone())),
            show(&l),
            show(&r)
        );
    }
    eprintln!("law compose_is_associative: {CASES} cases ({some} meet, {zero} zero)");
    assert!(some > CASES / 20, "generator makes too few meeting rows");
}

fn has_cut<W: Weight>(r: &Option<Row<W>>) -> bool {
    r.as_ref().is_some_and(|x| {
        x.groups
            .iter()
            .any(|g| g.w.cheapest().contains(&Guess::Widened))
    })
}

/// The guesses that the row holds for kind `k`, without `Widened`, and
/// whether `Widened` is among them. `None` when the row has no group for `k`.
fn kind_guesses(r: &Row<CheapestSet>, k: u32) -> Option<(Vec<Guess>, bool)> {
    let g = r.groups.iter().find(|g| g.mask & (1 << k) != 0)?;
    let all = g.w.cheapest();
    Some((
        all.iter()
            .copied()
            .filter(|x| *x != Guess::Widened)
            .collect(),
        all.contains(&Guess::Widened),
    ))
}

/// `x` covers `y` after a cut: the ports and the kinds are the same, the in
/// path and the out path of `x` cover those of `y`, and
///
/// - `keeps` equal, or `x` is the row that does not keep the value (it reads
///   all below its in path and writes all of its out path, so it stands for
///   more than the same row that keeps the value);
/// - weights, kind by kind: the same guesses apart from `Widened`. Either row
///   may hold `Widened` (the covering row need not: an open path from an
///   earlier cut can make the row wide with no cut in its own products, while
///   the other bracketing cuts and gets narrow again).
fn row_covers(x: &Row<CheapestSet>, y: &Row<CheapestSet>) -> bool {
    let paths = x.in_port == y.in_port
        && x.out_port == y.out_port
        && x.mask() == y.mask()
        && y.in_path.covered_by(&x.in_path)
        && y.out_path.covered_by(&x.out_path);
    let keeps = x.keeps == y.keeps || !x.keeps;
    let weights = (0..32).all(|k| match (kind_guesses(x, k), kind_guesses(y, k)) {
        (None, None) => true,
        (Some((gx, _)), Some((gy, _))) => gx == gy,
        _ => false,
    });
    paths && keeps && weights
}

/// The law of composition on paths up to `K` items.
///
/// No product (ab, bc, (ab)c, a(bc)) is cut: the two bracketings are equal,
/// weights included.
///
/// A product is cut (a path passed `K` items and lost its tail, which adds the
/// guess `Widened` to the weight of the row): the two bracketings are both
/// zero or both rows (a cut keeps the first `K` items of a path, and a row
/// reads at most `K` items, so a mismatch that one bracketing sees cannot be
/// hidden in the other), and the two rows are equal, or one covers the other:
/// same ports and kinds; the in path and the out path of the covering row
/// cover those of the other; `keeps` equal or the covering row does not keep
/// the value; per kind, the same guesses apart from `Widened` (see
/// `row_covers`: either row may hold `Widened`).
#[test]
fn compose_is_associative_or_covers_when_cut() {
    let mut rng = StdRng::seed_from_u64(2);
    let (mut meet, mut cut, mut equal_cut, mut covering, mut both_zero) = (0, 0, 0, 0, 0);
    let mut other_has_widened = 0;
    let mut worst: Option<(usize, String)> = None;
    for case in 0..CASES * 2 {
        let a = rand_row(&mut rng, 0, 1, 4);
        let b = rand_row(&mut rng, 1, 2, 4);
        let c = rand_row(&mut rng, 2, 3, 4);
        let (l, r) = assoc(&a, &b, &c);
        let (ab, bc) = (compose(&a, &b), compose(&b, &c));
        let any_cut = has_cut(&ab) || has_cut(&bc) || has_cut(&l) || has_cut(&r);
        if l.is_some() || r.is_some() {
            meet += 1;
        }
        let ok = if !any_cut {
            l == r
        } else {
            cut += 1;
            match (&l, &r) {
                (None, None) => {
                    both_zero += 1;
                    true
                }
                (Some(_), None) | (None, Some(_)) => false,
                (Some(x), Some(y)) => {
                    if l == r {
                        equal_cut += 1;
                        true
                    } else if row_covers(x, y) || row_covers(y, x) {
                        covering += 1;
                        other_has_widened += (has_cut(&l) && has_cut(&r)) as usize;
                        true
                    } else {
                        false
                    }
                }
            }
        };
        if !ok {
            let size = [&a, &b, &c]
                .iter()
                .map(|x| x.in_path.len() + x.out_path.len())
                .sum::<usize>();
            let text = format!(
                "case {case} (cut in some product: {any_cut})\n a = {}\n b = {}\n c = {}\n (ab)c = {}\n a(bc) = {}",
                show(&Some(a.clone())),
                show(&Some(b.clone())),
                show(&Some(c.clone())),
                show(&l),
                show(&r)
            );
            if worst.as_ref().is_none_or(|(s, _)| size < *s) {
                worst = Some((size, text));
            }
        }
    }
    if let Some((_, text)) = worst {
        panic!("covering statement fails; smallest counterexample:\n{text}");
    }
    assert!(covering > 100, "the generator reaches few covering cases");
    assert!(
        other_has_widened > 0,
        "the generator does not reach a covering pair with a cut on both sides"
    );
    eprintln!("law compose_is_associative_or_covers_when_cut: {} cases ({meet} meet, {cut} with a cut, of these {equal_cut} equal, {covering} covering ({other_has_widened} with a cut on both sides), {both_zero} zero)", CASES * 2);
}

/// Rows whose paths are near the limit, with two contents for each place, so
/// that cuts are frequent and many paths meet. A cut must not make one
/// bracketing zero and the other not, and two rows must be equal or covering
/// as stated at `compose_is_associative_or_covers_when_cut`.
#[test]
fn cuts_keep_zero_and_covering_on_long_paths() {
    cuts_keep_zero_and_covering(2..=4, 0.5, |_, one| Content::field(one));
    // no field two times, as long paths have it
    set_long_paths(true);
    cuts_keep_zero_and_covering(2..=K, 0.8, |place, one| {
        Content::field(10 * place as u32 + one)
    });
}

/// `first`: how often a place has the first of its two contents.
fn cuts_keep_zero_and_covering(
    lengths: std::ops::RangeInclusive<usize>,
    first: f64,
    content: fn(usize, u32) -> Content,
) {
    let mut rng = StdRng::seed_from_u64(3);
    let path = |rng: &mut StdRng| {
        let n = rng.gen_range(lengths.clone());
        let items: Vec<Content> = (0..n)
            .map(|i| content(i, 2 - rng.gen_bool(first) as u32))
            .collect();
        Path::from_items(&items, rng.gen_bool(0.1)).0
    };
    let row = |rng: &mut StdRng, from, to| {
        let in_path = path(rng);
        let keeps = !in_path.rest() && rng.gen_bool(0.8);
        Row::new(
            Port::Node(from),
            in_path,
            Port::Node(to),
            path(rng),
            keeps,
            rand_groups(rng),
        )
    };
    let (mut meet, mut cut, mut covering, mut keeps_differ) = (0, 0, 0, 0);
    for case in 0..CASES * 10 {
        let (a, b, c) = (
            row(&mut rng, 0, 1),
            row(&mut rng, 1, 2),
            row(&mut rng, 2, 3),
        );
        let (l, r) = assoc(&a, &b, &c);
        if has_cut(&compose(&a, &b)) || has_cut(&compose(&b, &c)) || has_cut(&l) || has_cut(&r) {
            cut += 1;
            if l.is_some() || r.is_some() {
                meet += 1;
            }
            if let (Some(x), Some(y)) = (&l, &r) {
                if x != y {
                    covering += 1;
                    keeps_differ += (x.keeps != y.keeps) as usize;
                }
                assert!(
                    x == y || row_covers(x, y) || row_covers(y, x),
                    "case {case}: neither equal nor covering\n a = {}\n b = {}\n c = {}\n (ab)c = {}\n a(bc) = {}",
                    show(&Some(a.clone())),
                    show(&Some(b.clone())),
                    show(&Some(c.clone())),
                    show(&l),
                    show(&r)
                );
            }
            assert_eq!(
                l.is_some(),
                r.is_some(),
                "case {case}\n a = {}\n b = {}\n c = {}\n (ab)c = {}\n a(bc) = {}",
                show(&Some(a.clone())),
                show(&Some(b.clone())),
                show(&Some(c.clone())),
                show(&l),
                show(&r)
            );
        }
    }
    eprintln!("law cuts_keep_zero_and_covering: {} cases ({cut} with a cut, {meet} meet, {covering} unequal, of these {keeps_differ} with different keeps)", CASES * 10);
    assert!(meet > 1000, "the generator reaches few meeting cuts");
    assert!(
        keeps_differ > 0,
        "the generator reaches no covering pair with different keeps"
    );
}

#[test]
fn identity_is_a_unit() {
    let mut rng = StdRng::seed_from_u64(3);
    for case in 0..CASES {
        let r = rand_row(&mut rng, 0, 1, 4);
        let id_in = Row::<CheapestSet>::identity(Port::Node(0), r.mask());
        let id_out = Row::<CheapestSet>::identity(Port::Node(1), r.mask());
        let l = compose(&id_in, &r);
        let rr = compose(&r, &id_out);
        assert!(
            l.as_ref() == Some(&r) && rr.as_ref() == Some(&r),
            "case {case}\n r = {}\n id.r = {}\n r.id = {}",
            show(&Some(r.clone())),
            show(&l),
            show(&rr)
        );
    }
    eprintln!("law identity_is_a_unit: {CASES} cases");
}

#[test]
fn zero_when_ports_or_prefixes_differ() {
    let mut rng = StdRng::seed_from_u64(4);
    let p = pool();
    let mut n = 0;
    for case in 0..CASES {
        let a = rand_row(&mut rng, 0, 1, 2);
        let b = rand_row(&mut rng, 5, 6, 2);
        assert!(compose(&a, &b).is_none(), "ports differ, case {case}");
        // A store of c then a load of d: zero when c and d do not match.
        let c = p[rng.gen_range(0..p.len())];
        let d = p[rng.gen_range(0..p.len())];
        if !c.matches(d) {
            let s = store_row::<CheapestSet>(Port::Node(0), c, Port::Node(1), 1);
            let l = load_row::<CheapestSet>(Port::Node(1), d, Port::Node(2), 1);
            assert!(
                compose(&s, &l).is_none(),
                "store {c:?} load {d:?} must be zero"
            );
            n += 1;
        }
    }
    eprintln!(
        "law zero_when_ports_or_prefixes_differ: {CASES} cases ({n} non-matching content pairs)"
    );
    assert!(n > CASES / 10);
}

#[test]
fn store_then_load_cancels() {
    let mut rng = StdRng::seed_from_u64(5);
    let p = pool();
    for case in 0..CASES {
        let c = p[rng.gen_range(0..p.len())];
        let kinds = rng.gen_range(1..16u32);
        let s = store_row::<CheapestSet>(Port::Node(0), c, Port::Node(1), kinds);
        let l = load_row::<CheapestSet>(Port::Node(1), c, Port::Node(2), kinds);
        let got = compose(&s, &l);
        let want = copy_row::<CheapestSet>(Port::Node(0), Port::Node(2), kinds);
        assert!(
            got.as_ref() == Some(&want),
            "case {case}: store {c:?} load {c:?} = {}",
            show(&got)
        );
        // a matching but different content: the data may be read back.
        let d = p[rng.gen_range(0..p.len())];
        let l2 = load_row::<CheapestSet>(Port::Node(1), d, Port::Node(2), kinds);
        let got2 = compose(&s, &l2);
        assert_eq!(
            got2.is_some(),
            c.matches(d),
            "case {case}: store {c:?} load {d:?}"
        );
    }
    eprintln!("law store_then_load_cancels: {CASES} cases");
}

#[test]
fn open_paths_meet_everything_below() {
    let mut rng = StdRng::seed_from_u64(6);
    let kinds = 1;
    for case in 0..CASES {
        let head = rand_path(&mut rng, 3).without_rest();
        let rho = rand_path(&mut rng, 1);
        let (deep, cut) = head.concat(rho);
        if cut || head.rest() {
            continue;
        }
        let open = head.with_rest();
        // `alpha.*` meets `alpha.rho`, and `alpha.rho` meets `alpha.*`.
        let w = |from, to, ip, op, keeps| {
            Row::<CheapestSet>::new(
                Port::Node(from),
                ip,
                Port::Node(to),
                op,
                keeps,
                vec![Group::new(kinds, CheapestSet::one())],
            )
        };
        let a_open = w(0, 1, Path::EMPTY, open, true);
        let b_deep = w(1, 2, deep, Path::EMPTY, true);
        assert!(
            compose(&a_open, &b_deep).is_some(),
            "case {case}: {head:?}.* then {deep:?}"
        );
        let a_deep = w(0, 1, Path::EMPTY, deep, true);
        let b_open = w(1, 2, open, Path::EMPTY, false);
        assert!(
            compose(&a_deep, &b_open).is_some(),
            "case {case}: {deep:?} then {head:?}.*"
        );
        // A load from an open fact gives an open fact.
        let c = Content::field(9);
        let fact = w(0, 1, Path::EMPTY, Path::DEEP, true);
        let load = load_row::<CheapestSet>(Port::Node(1), c, Port::Node(2), kinds);
        let got = compose(&fact, &load).expect("load from .* meets");
        assert!(
            got.out_path.rest(),
            "case {case}: load from .* must be open, got {:?}",
            got.out_path
        );
        // A row applied to an open fact gives out.beta.*
        let beta = rand_path(&mut rng, 2).without_rest();
        let row = w(1, 2, Path::EMPTY, beta, true);
        let got = compose(&fact, &row).unwrap();
        assert_eq!(got.out_path, beta.with_rest(), "case {case}");
    }
    eprintln!("law open_paths_meet_everything_below: {CASES} cases");
}

#[test]
fn map_value_meets_map_value_at() {
    let mv = Content::map_value();
    let k1 = Content::map_value_at(1);
    let k2 = Content::map_value_at(2);
    assert!(mv.matches(k1) && k1.matches(mv));
    assert!(k1.matches(k1));
    assert!(!k1.matches(k2));
    assert!(Content::unknown().matches(k2) && k2.matches(Content::unknown()));
    // matching is not transitive: k1 ~ mv ~ k2 but k1 !~ k2
    let mut rng = StdRng::seed_from_u64(7);
    let p = pool();
    for _ in 0..CASES {
        let (a, b) = (p[rng.gen_range(0..p.len())], p[rng.gen_range(0..p.len())]);
        assert_eq!(
            a.matches(b),
            b.matches(a),
            "matching must be symmetric: {a:?} {b:?}"
        );
        let s = store_row::<CheapestSet>(Port::Node(0), a, Port::Node(1), 1);
        let l = load_row::<CheapestSet>(Port::Node(1), b, Port::Node(2), 1);
        assert_eq!(compose(&s, &l).is_some(), a.matches(b));
    }
    eprintln!("law map_value_meets_map_value_at: {CASES} cases");
}

// ---- weights ----

fn rg(rng: &mut StdRng) -> Guess {
    Guess::Leaf {
        callee: rng.gen_range(0..4),
        i: 0,
        j: rng.gen_range(0..2),
    }
}

fn rand_cs(rng: &mut StdRng) -> CheapestSet {
    CheapestSet::from_guesses((0..rng.gen_range(0..4)).map(|_| rg(rng)).collect())
}

/// A weight with room for every set the generator makes: the laws that need
/// no dropped set are tested on it.
type WideSets = BoundedSets<64>;

fn rand_ms(rng: &mut StdRng) -> WideSets {
    let mut w = WideSets::zero();
    for _ in 0..rng.gen_range(0..3) {
        let mut s = WideSets::one();
        for _ in 0..rng.gen_range(0..3) {
            s = s.times(&WideSets::guess(rg(rng)));
        }
        w = w.join(&s);
    }
    w
}

fn basic_weight_laws<W: Weight>(name: &str, mut gen: impl FnMut(&mut StdRng) -> W, seed: u64) {
    let mut rng = StdRng::seed_from_u64(seed);
    for case in 0..CASES {
        let (a, b, c) = (gen(&mut rng), gen(&mut rng), gen(&mut rng));
        assert_eq!(
            a.times(&b).times(&c),
            a.times(&b.times(&c)),
            "{name} times assoc, case {case}: {a:?} {b:?} {c:?}"
        );
        assert_eq!(a.times(&b), b.times(&a), "{name} times comm, case {case}");
        assert_eq!(a.times(&W::one()), a, "{name} one is the unit, case {case}");
        assert_eq!(a.join(&a), a, "{name} join idempotent, case {case}");
        assert_eq!(
            a.join(&b),
            b.join(&a),
            "{name} join comm, case {case}: {a:?} {b:?}"
        );
        assert_eq!(
            a.join(&b).join(&c),
            a.join(&b.join(&c)),
            "{name} join assoc, case {case}"
        );
    }
    eprintln!("law weight basics ({name}): {CASES} cases");
}

#[test]
fn cheapest_set_basic_laws() {
    basic_weight_laws("CheapestSet", rand_cs, 8);
}

#[test]
fn min_sets_basic_laws() {
    basic_weight_laws("MinSets", rand_ms, 9);
}

#[test]
fn min_sets_distribute() {
    let mut rng = StdRng::seed_from_u64(10);
    for case in 0..CASES {
        let (a, b, c) = (rand_ms(&mut rng), rand_ms(&mut rng), rand_ms(&mut rng));
        assert_eq!(
            a.times(&b.join(&c)),
            a.times(&b).join(&a.times(&c)),
            "case {case}: a={a:?} b={b:?} c={c:?}"
        );
    }
    eprintln!("law min_sets_distribute: {CASES} cases");
}

/// By design, one cheapest set does not distribute: `times` is a union, and
/// no total order on sets is monotone under union. The smallest counterexample
/// is printed. This test asserts that the counterexample exists, so the
/// definition cannot change without notice. `MinSets` restores the law.
#[test]
fn cheapest_set_does_not_distribute() {
    let g = |c| Guess::Leaf {
        callee: c,
        i: 0,
        j: 0,
    };
    let a = CheapestSet::from_guesses(vec![g(1), g(2)]);
    let b = CheapestSet::from_guesses(vec![g(3)]);
    let c = CheapestSet::from_guesses(vec![g(1), g(2)]);
    // b has one guess, c has two: join keeps b, and a x b has three guesses.
    // But a x c has two guesses, so the right side is cheaper.
    let left = a.times(&b.join(&c));
    let right = a.times(&b).join(&a.times(&c));
    eprintln!("smallest counterexample: a={a:?} b={b:?} c={c:?}\n  a x (b + c) = {left:?}\n  (a x b) + (a x c) = {right:?}");
    assert_ne!(left, right);
}

/// The bounded weight keeps the cheapest sets, marks the drop, and the mark
/// survives a product and a join.
#[test]
fn min_sets_bound_keeps_cheapest_and_marks() {
    let g = |c| Guess::Leaf {
        callee: c,
        i: 0,
        j: 0,
    };
    let mut w = MinSets::zero();
    for c in 0..(MIN_SETS_LIMIT as u32 + 3) {
        w = w.join(&MinSets::guess(g(c)));
    }
    assert_eq!(w.sets().len(), MIN_SETS_LIMIT);
    assert!(w.truncated());
    assert_eq!(w.cheapest(), &[g(0)]);
    let small = MinSets::guess(g(100));
    assert!(!small.truncated());
    assert!(w.times(&small).truncated());
    assert!(small.join(&w).truncated());
    assert!(!MinSets::one().truncated());
    // the cheapest set is the same with or without the bound
    let wide = (0..(MIN_SETS_LIMIT as u32 + 3))
        .fold(WideSets::zero(), |a, c| a.join(&WideSets::guess(g(c))));
    assert_eq!(wide.cheapest(), w.cheapest());
    assert!(!wide.truncated());
}

// ---- the bound on guess sets ----

/// A set with more than the bound collapses into one guess `Many` that keeps
/// the names of the guesses it replaced. Twelve assumed calls give one
/// collapsed set, not a set of twelve guesses.
#[test]
fn a_set_over_the_bound_collapses_into_many() {
    let g: Vec<Guess> = (0..12).map(Guess::Untyped).collect();
    let w = CheapestSet::from_guesses(g);
    assert_eq!(w.cheapest().len(), 1, "one guess: {w:?}");
    let Guess::Many(bits) = w.cheapest()[0] else {
        panic!("a collapsed set holds Many: {w:?}")
    };
    assert_eq!(flow::algebra::many_names(bits), vec!["untyped"]);
}

/// A set under the bound keeps its guesses.
#[test]
fn a_set_under_the_bound_keeps_its_guesses() {
    let g: Vec<Guess> = (0..MANY_GUESS_BOUND as u32).map(Guess::Untyped).collect();
    let w = CheapestSet::from_guesses(g);
    assert_eq!(w.cheapest().len(), MANY_GUESS_BOUND);
}

/// A collapsed set costs more than any set without `Many`.
#[test]
fn a_collapsed_set_costs_more_than_a_plain_set() {
    let many = CheapestSet::from_guesses(
        (0..MANY_GUESS_BOUND as u32 + 1)
            .map(Guess::Untyped)
            .collect(),
    );
    let plain = CheapestSet::from_guesses((100..100 + 5).map(Guess::Untyped).collect());
    assert_eq!(plain.cost_cmp(&many), std::cmp::Ordering::Less);
}

/// The product of two sets over the bound collapses into one `Many`, and
/// `MinSets` keeps one collapsed set, not several.
#[test]
fn min_sets_collapse_into_one_many() {
    let big = |base: u32| -> Vec<Guess> {
        (0..MANY_GUESS_BOUND as u32 + 1)
            .map(|i| Guess::Untyped(base + i))
            .collect()
    };
    let two: MinSets = <MinSets as Weight>::guess(Guess::Untyped(0))
        .times(&<MinSets as Weight>::guess(Guess::Untyped(1)));
    let m = two.times(&BoundedSets::from_sets(vec![big(0), big(100)]));
    let sets = m.all_sets();
    assert_eq!(sets.len(), 1, "one set: {sets:?}");
    assert!(matches!(sets[0][0], Guess::Many(_)));
}

/// The collapse counter counts events: sets that go over the bound. The
/// product of two already-collapsed sets merges them into one `Many`
/// without a new collapse, so it adds no event.
#[test]
fn the_collapse_counter_counts_sets_over_the_bound_only() {
    let big: Vec<Guess> = (0..MANY_GUESS_BOUND as u32 + 1)
        .map(Guess::Untyped)
        .collect();
    let before = flow::algebra::collapsed_events();
    let w = MinSets::from_sets(vec![big]);
    assert_eq!(
        flow::algebra::collapsed_events(),
        before + 1,
        "one set over the bound: one event"
    );
    let m = w.times(&w);
    assert_eq!(
        flow::algebra::collapsed_events(),
        before + 1,
        "the product of two collapsed sets adds no event"
    );
    let sets = m.all_sets();
    assert_eq!(sets.len(), 1);
    assert!(matches!(sets[0][0], Guess::Many(_)), "{sets:?}");
}
