//! Functions that call each other need rounds. When a group uses up its work, it
//! is closed before the last round. The values that go through its calls still
//! reach all their ends, whatever the place where the work ended: a finding that
//! needs the calls inside the group can get the guess `widened`.

mod small;
use flow::cli::JFinding;
use flow::ir::*;
use flow::settings::Settings;
use small::*;

/// The findings with this work for a group, and the number of closed groups.
fn solve(p: &Program, work: u64, threads: usize) -> (Vec<JFinding>, u64) {
    let mut settings = Settings::product();
    settings.limits.work_per_group = work;
    settings.threads = threads;
    let (found, stats) = run_with(p, "", &settings);
    (found, stats.scc_widened_components)
}

/// Solve the program with each work up to `most`. Gives the number of runs that
/// closed a group.
#[track_caller]
fn keeps_all(p: &Program, findings: usize, most: u64) -> usize {
    let (exact, closed) = solve(p, 0, 1);
    assert_eq!((exact.len(), closed), (findings, 0), "0 is no limit");
    let ends = |found: &[JFinding]| -> Vec<(String, String)> {
        let end = |f: &JFinding| (f.source.function.clone(), f.sink.function.clone());
        let mut all: Vec<_> = found.iter().map(end).collect();
        all.sort();
        all
    };
    let mut runs = 0;
    for work in 1..=most {
        let (found, closed) = solve(p, work, 1);
        assert_eq!(ends(&found), ends(&exact), "work {work}");
        for f in &found {
            let is_wide = f.guesses.iter().any(|g| g.starts_with("widened"));
            assert_eq!(f.tier == 2, is_wide, "work {work}: {f:#?}");
        }
        assert_eq!(solve(p, work, 8).0, found, "work {work}, 8 threads");
        runs += usize::from(closed > 0);
    }
    runs
}

/// `func f<i>(x) { show(x.name); f<i+1>({name: x.name}) }` in a ring, declared in
/// this order. Without `each` only the last function shows the name.
fn ring(order: &[usize], each: bool) -> Program {
    let mut p = Program::new();
    let name = part(&mut p, "name");
    let mut ids = vec![0; order.len()];
    for i in order {
        ids[*i] = p.declare(&format!("f{i}"));
    }
    for (i, id) in ids.iter().enumerate() {
        let mut b = FuncBuilder::new(*id, &format!("f{i}"));
        let (x, text, o) = (b.param(0, P), b.local(S), b.local(P));
        b.load(x, name, text);
        if each || i + 1 == ids.len() {
            show(&mut p, &mut b, "one.Do", text);
        }
        b.store(text, name, o);
        own(&mut b, ids[(i + 1) % ids.len()], &[o], &[]);
        b.finish(&mut p);
    }
    add(&mut p, "main", |p, b| {
        let (o, x) = (b.local(P), data(p, b));
        b.store(x, name, o);
        own(b, ids[0], &[o], &[]);
    });
    p
}

#[test]
fn each_function_of_a_ring_shows_the_data() {
    let mixed = [3, 7, 1, 9, 0, 5, 2, 8, 4, 6];
    let (up, down): (Vec<usize>, Vec<usize>) = ((0..10).collect(), (0..10).rev().collect());
    for order in [&mixed[..], &up, &down] {
        let runs = keeps_all(&ring(order, true), 10, 200);
        assert!(runs > 20, "{runs} runs closed the group");
    }
}

/// Here the way to the end goes through all the functions, so it needs a pass in
/// the right direction.
#[test]
fn the_last_function_of_a_ring_shows_the_data() {
    let (up, down): (Vec<usize>, Vec<usize>) = ((0..10).collect(), (0..10).rev().collect());
    for order in [&up, &down] {
        let runs = keeps_all(&ring(order, false), 1, 200);
        assert!(runs > 20, "{runs} runs closed the group");
    }
}

/// `func rotate(t) { top(w); u := rotate(t); return {a: t.a, b: u.a, c: u.b} }`,
/// `func use(w) { shows(rotate(w.q)) }` and `func top(w) { use(w) }`: each round
/// finds one more field that has the data, and `shows` has an end for each field.
#[test]
fn the_fields_come_one_after_the_other() {
    for order in [["rotate", "use", "top"], ["top", "use", "rotate"]] {
        let mut p = Program::new();
        let [a, b, c, q] = ["a", "b", "c", "q"].map(|name| part(&mut p, name));
        let ids = order.map(|name| p.declare(name));
        let of = |name| ids[order.iter().position(|n| *n == name).unwrap()];
        // an end of its own for each field
        let ends = ["shows a", "shows b", "shows c"].map(|name| shows(&mut p, name, "one.Do"));
        let all = p.declare("shows");
        let mut f = FuncBuilder::new(all, "shows");
        let t = f.param(0, P);
        for (field, end) in [a, b, c].into_iter().zip(ends) {
            let text = f.local(S);
            f.load(t, field, text);
            own(&mut f, end, &[text], &[]);
        }
        f.finish(&mut p);
        let mut f = FuncBuilder::new(of("rotate"), "rotate");
        let (t, w, new, r) = (f.param(0, P), f.local(P), f.local(P), f.ret(0, P));
        own(&mut f, of("top"), &[w], &[]);
        let u = own(&mut f, of("rotate"), &[t], &[P])[0];
        for (from, field, to) in [(t, a, a), (u, a, b), (u, b, c)] {
            let text = f.local(S);
            f.load(from, field, text);
            f.store(text, to, new);
        }
        f.copy(new, r);
        f.finish(&mut p);
        let mut f = FuncBuilder::new(of("use"), "use");
        let (w, t) = (f.param(0, P), f.local(P));
        f.load(w, q, t);
        let t = own(&mut f, of("rotate"), &[t], &[P])[0];
        own(&mut f, all, &[t], &[]);
        f.finish(&mut p);
        let mut f = FuncBuilder::new(of("top"), "top");
        let w = f.param(0, P);
        own(&mut f, of("use"), &[w], &[]);
        f.finish(&mut p);
        add(&mut p, "main", |p, f| {
            let (w, t, x) = (f.local(P), f.local(P), data(p, f));
            f.store(x, a, t);
            f.store(t, q, w);
            own(f, of("top"), &[w], &[]);
        });
        let runs = keeps_all(&p, 3, 300);
        assert!(runs > 20, "{runs} runs closed the group");
    }
}

/// `func calls(x) { h := gives(); h(x) }` and `func gives() { calls(""); return shows }`
#[test]
fn a_function_of_the_group_gives_the_function_that_shows_the_data() {
    for order in [["calls", "gives"], ["gives", "calls"]] {
        let mut p = Program::new();
        let shows = shows(&mut p, "shows", "one.Do");
        let ids = order.map(|name| p.declare(name));
        let of = |name| ids[usize::from(order[1] == name)];
        let mut b = FuncBuilder::new(of("calls"), "calls");
        let x = b.param(0, S);
        let h = own(&mut b, of("gives"), &[], &[F])[0];
        b.call_value(h, &[x], &[]);
        b.finish(&mut p);
        let mut b = FuncBuilder::new(of("gives"), "gives");
        let (text, r) = (b.local(S), b.ret(0, F));
        own(&mut b, of("calls"), &[text], &[]);
        let f = b.func_ref(shows);
        b.copy(f, r);
        b.finish(&mut p);
        add(&mut p, "main", |p, b| {
            let x = data(p, b);
            own(b, of("calls"), &[x], &[]);
        });
        let runs = keeps_all(&p, 1, 60);
        assert!(runs > 3, "{runs} runs closed the group");
    }
}

/// `func f(a, b) { g(a); return b }` and `func g(a) { return f("", a) }`: the way
/// of `b` does not need the group, so it is exact also when the group is closed.
#[test]
fn a_way_that_does_not_need_the_group_stays_exact() {
    for order in [["f", "g"], ["g", "f"]] {
        let mut p = Program::new();
        let ids = order.map(|name| p.declare(name));
        let of = |name| ids[usize::from(order[1] == name)];
        let mut b = FuncBuilder::new(of("f"), "f");
        let (x, y, r) = (b.param(0, S), b.param(1, S), b.ret(0, S));
        let back = own(&mut b, of("g"), &[x], &[S])[0];
        b.copy(back, r);
        b.copy(y, r);
        b.finish(&mut p);
        let mut b = FuncBuilder::new(of("g"), "g");
        let (x, text, r) = (b.param(0, S), b.local(S), b.ret(0, S));
        let back = own(&mut b, of("f"), &[text, x], &[S])[0];
        b.copy(back, r);
        b.finish(&mut p);
        for (at, name) in ["first", "second"].into_iter().enumerate() {
            add(&mut p, name, |p, b| {
                let mut args = [b.local(S), b.local(S)];
                args[at] = data(p, b);
                let back = own(b, of("f"), &args, &[S])[0];
                show(p, b, "one.Do", back);
            });
        }
        assert!(keeps_all(&p, 2, 60) > 3);
        for work in 1..=60 {
            let second = |f: &&JFinding| f.source.function == "second";
            let (found, _) = solve(&p, work, 1);
            let tiers: Vec<u8> = found.iter().filter(second).map(|f| f.tier).collect();
            assert_eq!(tiers, [1], "work {work}: {found:#?}");
        }
    }
}
