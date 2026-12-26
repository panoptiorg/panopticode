//! A run with several threads gives the same as a run with one: the same bytes
//! in the file of the findings, and the same numbers.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto;
use flow::solve::{Disturb, Solver, Stats, ThreadCounts};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::BTreeSet;
use std::path::{Path as File, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;

struct Run {
    /// The file of the findings.
    file: Vec<u8>,
    findings: usize,
    stats: Stats,
    counts: ThreadCounts,
    /// The threads at the end: one when it had to go on alone.
    threads: usize,
}

/// Solve the program with a scan's options. Each run has a thread of its own,
/// as each run of the program has: nothing of the run before stays.
fn run(p: &Program, threads: usize, disturb: Disturb) -> Run {
    run_with_sets(p, threads, disturb, u16::MAX as u32)
}

/// The same with room for so many sets of left out places.
fn run_with_sets(p: &Program, threads: usize, disturb: Disturb, sets: u32) -> Run {
    let run = || {
        left_out::set_most(sets);
        solve(p.clone(), threads, disturb)
    };
    std::thread::scope(|s| s.spawn(run).join().expect("a run"))
}

fn solve(mut p: Program, threads: usize, disturb: Disturb) -> Run {
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.threads = threads;
    s.disturb = disturb;
    s.limits.function_places = true;
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.limits.struct_paths = true;
    s.limits.overwrites = true;
    s.limits.shared_results = true;
    s.limits.skip_covered = true;
    s.limits.paths_per_node = 4;
    s.limits.paths_per_pair = 4;
    s.limits.rows_per_function = 64;
    s.limits.facts_per_static = 32;
    s.solve_all();
    let findings = s.findings();
    let out = file("json");
    flow::cli::write_findings_json(out.to_str().unwrap(), &p, &cat, &findings)
        .expect("the file of the findings");
    let bytes = std::fs::read(&out).expect("the file of the findings");
    std::fs::remove_file(&out).expect("the file of this run");
    let stats = s.stats.clone();
    Run {
        file: bytes,
        findings: findings.len(),
        stats,
        counts: s.thread_counts,
        threads: s.threads,
    }
}

/// A new name for a file.
fn file(kind: &str) -> PathBuf {
    static FILES: AtomicU32 = AtomicU32::new(0);
    let n = FILES.fetch_add(1, Ordering::Relaxed);
    File::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("threads-{}-{n}.{kind}", std::process::id()))
}

#[track_caller]
fn equal(one: &Run, many: &Run, what: &str) {
    assert!(
        one.file == many.file,
        "{what}: {} findings with one thread, {} with several",
        one.findings,
        many.findings
    );
    assert_eq!(one.stats, many.stats, "{what}");
}

/// The run with one thread, and the counts of a run with 8 threads and of one
/// in which they do not wait for each other. All give the same.
#[track_caller]
fn same_with_threads(p: &Program) -> (Run, ThreadCounts, ThreadCounts) {
    let one = run(p, 1, Disturb::default());
    assert_eq!(one.counts.solves, 0, "one thread needs no others");
    let many = run(p, 8, Disturb::default());
    equal(&one, &many, "8 threads");
    let hasty = run(
        p,
        8,
        Disturb {
            hasty: true,
            ..Disturb::default()
        },
    );
    equal(&one, &hasty, "8 threads that do not wait");
    (one, many.counts, hasty.counts)
}

/// `func(o, s) { <sink>(s) }`
fn shows(p: &mut Program, name: &str, sink: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let s = b.param(0, S);
    let c = p.extern_callee(sink);
    b.call(Disp::Static, static_call(c), false, &[s], &[]);
    b.finish(p);
    id
}

fn source(p: &mut Program, b: &mut FuncBuilder) -> NodeId {
    let c = p.extern_callee("src.Get");
    b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0]
}

/// `func init() { var = f }`
fn set_var(p: &mut Program, var: &str, f: u32) {
    let name = format!("pkg.init {var}");
    let id = p.declare(&name);
    let mut b = FuncBuilder::new(id, &name);
    let v = b.func_ref(f);
    let g = b.global(p, var, P);
    b.store(v, Content::deref(), g);
    b.finish(p);
}

/// The value of the variable `var`.
fn read_var(p: &mut Program, b: &mut FuncBuilder, var: &str) -> NodeId {
    let g = b.global(p, var, P);
    let x = b.local(F);
    b.load(g, Content::deref(), x);
    x
}

/// `func name(s) { var(s) }`, with `steps` more copies.
fn gives_to_var(p: &mut Program, name: &str, var: &str, steps: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let mut s = b.param(0, S);
    for _ in 0..steps {
        let next = b.local(S);
        b.copy(s, next);
        s = next;
    }
    let f = read_var(p, &mut b, var);
    b.call_value(f, &[s], &[]);
    b.finish(p);
    id
}

#[test]
fn functions_that_do_not_know_each_other() {
    let mut p = Program::new();
    for i in 0..400 {
        let shows = shows(
            &mut p,
            &format!("show{i}"),
            if i % 3 == 0 { "log.Do" } else { "sink.Do" },
        );
        let name = format!("handle{i}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let s = source(&mut p, &mut b);
        b.call(
            Disp::Static,
            static_call(Callee::Func(shows)),
            false,
            &[s],
            &[],
        );
        b.finish(&mut p);
    }
    let (one, many, hasty) = same_with_threads(&p);
    assert_eq!(one.findings, 400);
    // nobody waits in vain, and each function is solved once
    assert_eq!((many.solves, many.stopped, many.not_taken), (800, 0, 0));
    assert!(hasty.solves >= 800);
}

/// `f0` calls `f1`, and so on, and the last one calls `f0`: they are solved
/// together, before the functions that call them.
#[test]
fn functions_that_call_each_other_in_a_circle() {
    let mut p = Program::new();
    for circle in 0..20 {
        let name = |i: usize| format!("f{circle}.{i}");
        let ids: Vec<u32> = (0..5).map(|i| p.declare(&name(i))).collect();
        for i in 0..5 {
            let mut b = FuncBuilder::new(ids[i], &name(i));
            let (s, r) = (b.param(0, S), b.ret(0, S));
            let next = Callee::Func(ids[(i + 1) % 5]);
            let back = b.call(Disp::Static, static_call(next), false, &[s], &[S]).1[0];
            b.copy(back, r);
            match i {
                2 => {
                    let c = p.extern_callee("sink.Do");
                    b.call(Disp::Static, static_call(c), false, &[s], &[]);
                }
                4 => b.copy(s, r),
                _ => {}
            }
            b.finish(&mut p);
        }
        let name = format!("use{circle}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let s = source(&mut p, &mut b);
        let back = b
            .call(
                Disp::Static,
                static_call(Callee::Func(ids[3])),
                false,
                &[s],
                &[S],
            )
            .1[0];
        let c = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(c), false, &[back], &[]);
        b.finish(&mut p);
    }
    let (one, many, _) = same_with_threads(&p);
    assert_eq!(one.findings, 40);
    assert!(one.stats.scc_rounds > 0);
    assert_eq!((many.solves, many.not_taken), (40, 0));
}

/// Variables hold functions that give the data to the next variable, so each
/// pass over the shared places finds one more step.
#[test]
fn passes_over_shared_places() {
    let mut p = Program::new();
    for chain in 0..20 {
        let var = |i: usize| format!("pkg.v{chain}.{i}");
        let last = shows(&mut p, &format!("show{chain}"), "sink.Do");
        set_var(&mut p, &var(4), last);
        for i in 0..4 {
            let f = gives_to_var(&mut p, &format!("step{chain}.{i}"), &var(i + 1), 0);
            set_var(&mut p, &var(i), f);
        }
        let name = format!("use{chain}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let s = source(&mut p, &mut b);
        let f = read_var(&mut p, &mut b, &var(0));
        b.call_value(f, &[s], &[]);
        b.finish(&mut p);
    }
    let (one, ..) = same_with_threads(&p);
    assert_eq!(one.findings, 20);
    assert!(one.stats.place_passes > 0);
    assert!(one.stats.place_solves > 0);
}

/// A function that nobody knew before the pass. `get` finds two functions in
/// variables, `hidden` and `same`, and returns `same(hidden)`; `use` calls what
/// it gets. Before the pass nobody can say what `same` returns, so nobody knows
/// that `use` needs `hidden`. Many functions above `use` wait, so `use` comes
/// early. `hidden` reads a variable too, so the same pass solves it, but nobody
/// seems to need it, and it comes late. The solve of `use` stops and waits for
/// it.
#[test]
fn a_callee_that_a_solve_finds_on_its_way() {
    let mut p = Program::new();
    let last = shows(&mut p, "show", "sink.Do");
    let get = p.declare("get");
    let mut b = FuncBuilder::new(get, "get");
    let (f, r) = (read_var(&mut p, &mut b, "pkg.hidden"), b.ret(0, F));
    let nothing = b.constant(&mut p, "0", S);
    b.call_value(f, &[nothing], &[]);
    let same = read_var(&mut p, &mut b, "pkg.same");
    let out = b.call_value(same, &[f], &[F]).1[0];
    b.copy(out, r);
    b.finish(&mut p);
    let same = p.declare("same");
    let mut b = FuncBuilder::new(same, "same");
    let (f, r) = (b.param(0, F), b.ret(0, F));
    b.copy(f, r);
    b.finish(&mut p);
    let hidden = gives_to_var(&mut p, "hidden", "pkg.last", 0);
    set_var(&mut p, "pkg.last", last);
    set_var(&mut p, "pkg.same", same);
    set_var(&mut p, "pkg.hidden", hidden);
    for i in 0..300 {
        gives_to_var(&mut p, &format!("other{i}"), "pkg.last", 20);
    }

    let mut below = p.declare("use");
    let mut b = FuncBuilder::new(below, "use");
    let s = b.param(0, S);
    let f = b
        .call(
            Disp::Static,
            static_call(Callee::Func(get)),
            false,
            &[],
            &[F],
        )
        .1[0];
    b.call_value(f, &[s], &[]);
    b.finish(&mut p);
    for i in 0..40 {
        let name = format!("above{i}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let s = if i == 39 {
            source(&mut p, &mut b)
        } else {
            b.param(0, S)
        };
        b.call(
            Disp::Static,
            static_call(Callee::Func(below)),
            false,
            &[s],
            &[],
        );
        b.finish(&mut p);
        below = id;
    }

    let (one, many, _) = same_with_threads(&p);
    assert_eq!(one.findings, 1);
    // a machine with much other work can start the threads in another order
    let mut stopped = many.stopped;
    for _ in 0..50 {
        if stopped > 0 {
            break;
        }
        let many = run(&p, 8, Disturb::default());
        equal(&one, &many, "8 threads, again");
        stopped = many.counts.stopped;
    }
    assert!(stopped > 0, "no solve waited for the hidden function");
}

/// Threads that do not wait read results that are not there. The run finds
/// each of them, and solves the function again.
#[test]
fn a_wrong_read_is_found() {
    let mut p = Program::new();
    let mut below = shows(&mut p, "show", "sink.Do");
    for i in 0..200 {
        let name = format!("f{i}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let s = if i == 199 {
            source(&mut p, &mut b)
        } else {
            b.param(0, S)
        };
        b.call(
            Disp::Static,
            static_call(Callee::Func(below)),
            false,
            &[s],
            &[],
        );
        b.finish(&mut p);
        below = id;
    }
    let (one, many, hasty) = same_with_threads(&p);
    assert_eq!(one.findings, 1);
    assert_eq!((many.solves, many.not_taken), (201, 0));
    assert!(hasty.not_taken > 0, "{hasty:?}");
    assert_eq!(hasty.solves, 201 + hasty.not_taken);
}

/// `func(o, s) { o.<field> = 0; log(o) }`, with `steps` copies of the text
/// first. The caller hears that all of the object goes to the log, but not this
/// field.
fn hides(p: &mut Program, name: &str, field: &str, steps: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let (o, mut s) = (b.param(0, P), b.param(1, S));
    for _ in 0..steps {
        let next = b.local(S);
        b.copy(s, next);
        s = next;
    }
    let (zero, field, log) = (
        b.constant(p, "0", S),
        p.field(field),
        p.extern_callee("log.Do"),
    );
    b.store(zero, field, o);
    b.call(Disp::Static, static_call(log), false, &[o], &[]);
    b.ordered = true;
    b.finish(p);
    let flow = &mut p.funcs[id as usize].flow;
    let steps = steps as u32 + 1;
    flow.blocks = vec![proto::Block {
        steps,
        sites: 1,
        ..proto::Block::default()
    }];
    flow.sites[0].step = steps;
    id
}

/// Here a slow function sees the second one of two fields first. The functions
/// after it are ready before it is. So many of the two fields hold a text from
/// outside.
fn slow_and_fast(tainted: usize) -> Program {
    let mut p = Program::new();
    for i in 0..20 {
        let (a, b) = (format!("A{i}"), format!("B{i}"));
        hides(&mut p, &format!("slow{i}"), &b, 3000);
        let below = [
            hides(&mut p, &format!("first{i}"), &a, 0),
            hides(&mut p, &format!("second{i}"), &b, 0),
        ];
        let name = format!("both{i}");
        let both = p.declare(&name);
        let mut f = FuncBuilder::new(both, &name);
        let (o, s) = (f.param(0, P), f.param(1, S));
        for id in below {
            f.call(
                Disp::Static,
                static_call(Callee::Func(id)),
                false,
                &[o, s],
                &[],
            );
        }
        f.finish(&mut p);
        let name = format!("handle{i}");
        let id = p.declare(&name);
        let mut f = FuncBuilder::new(id, &name);
        let (s, o) = (source(&mut p, &mut f), f.local(P));
        for field in [a, b].iter().take(tainted) {
            f.store(s, p.field(field), o);
        }
        f.call(
            Disp::Static,
            static_call(Callee::Func(both)),
            false,
            &[o, s],
            &[],
        );
        f.finish(&mut p);
    }
    p
}

/// Two paths that leave out different fields are in the order in which the run
/// saw the two fields first. The fast functions take the other order, and the
/// run finds that out.
#[test]
fn fields_that_paths_leave_out() {
    let p = slow_and_fast(2);
    let (one, many, _) = same_with_threads(&p);
    // each of the two fields goes to one of the two logs
    assert_eq!(one.findings, 40);
    // a machine with much other work can start the threads in another order
    let mut again = many.not_taken;
    for _ in 0..50 {
        if again > 0 {
            break;
        }
        let many = run(&p, 8, Disturb::default());
        equal(&one, &many, "8 threads, again");
        again = many.counts.not_taken;
    }
    assert!(again > 0, "no function saw the fields in another order");
}

/// A run has room for a limited number of sets of left out places. After the
/// last one a path leaves out nothing, so more goes to the logs. The threads
/// see also the sets of functions that come later in the run: they do not
/// count, and the threads work up to the end.
#[test]
fn a_run_without_room_for_more_sets() {
    let p = slow_and_fast(1);
    let mut findings = BTreeSet::new();
    for sets in [0, 1, 2, 7, 20, 39] {
        let one = run_with_sets(&p, 1, Disturb::default(), sets);
        for (threads, hasty) in [(2, false), (8, false), (8, true)] {
            let many = run_with_sets(
                &p,
                threads,
                Disturb {
                    hasty,
                    ..Disturb::default()
                },
                sets,
            );
            equal(
                &one,
                &many,
                &format!("{sets} sets, {threads} threads, hasty: {hasty}"),
            );
            assert_eq!(many.threads, threads, "{sets} sets");
        }
        findings.insert(one.findings);
    }
    assert!(
        findings.len() > 3,
        "the room for sets says what a run finds: {findings:?}"
    );
}

/// The run solves a function again when it cannot take the result, two times if
/// it must. The threads go on, and only a third refusal stops them.
#[test]
fn a_result_that_the_run_does_not_take() {
    for seed in 0..12 {
        let p = random(seed, 40);
        let one = run(&p, 1, Disturb::default());
        for (at, times) in [(0, 1), (0, 2), (1, 1), (5, 2), (13, 1), (13, 2), (1, 3)] {
            for hasty in [false, true] {
                let many = run(
                    &p,
                    8,
                    Disturb {
                        refuse: Some((at, times)),
                        hasty,
                        ..Disturb::default()
                    },
                );
                equal(
                    &one,
                    &many,
                    &format!(
                        "program {seed}, function {at} is refused {times} times, hasty: {hasty}"
                    ),
                );
                assert_eq!(many.threads, if times < 3 { 8 } else { 1 });
            }
        }
    }
}

/// Without memory for more, only the first function goes on, and the solves of
/// the others wait in the middle. All of them come to their end.
#[test]
fn threads_without_memory() {
    let mut p = Program::new();
    for i in 0..12 {
        let slow = hides(&mut p, &format!("slow{i}"), &format!("A{i}"), 20_000);
        let name = format!("handle{i}");
        let id = p.declare(&name);
        let mut f = FuncBuilder::new(id, &name);
        let (s, o) = (source(&mut p, &mut f), f.local(P));
        f.store(s, p.field("B"), o);
        f.call(
            Disp::Static,
            static_call(Callee::Func(slow)),
            false,
            &[o, s],
            &[],
        );
        f.finish(&mut p);
    }
    for (p, is_slow) in [(p, true), (random(3, 40), false), (random(4, 40), false)] {
        let one = run(&p, 1, Disturb::default());
        for (no_memory, no_room) in [(true, false), (false, true), (true, true)] {
            for hasty in [false, true] {
                let many = run(
                    &p,
                    8,
                    Disturb {
                        no_memory,
                        no_room,
                        hasty,
                        ..Disturb::default()
                    },
                );
                equal(
                    &one,
                    &many,
                    &format!("no memory: {no_memory}, no room: {no_room}, hasty: {hasty}"),
                );
                assert_eq!(many.threads, 8);
                let waits = |ns: u64| ns > 0 || !is_slow;
                assert!(
                    waits(many.counts.paused_ns) || !no_memory || no_room,
                    "{:?}",
                    many.counts
                );
                assert!(waits(many.counts.held_ns) || !no_room, "{:?}", many.counts);
            }
        }
    }
}

/// The threads can stop in the middle of a pass, for example when the solve of
/// a function fails: one thread goes on from there.
#[test]
fn one_thread_goes_on_where_the_others_stop() {
    let p = random(7, 40);
    let one = run(&p, 1, Disturb::default());
    for at in [0, 1, 13, 30] {
        let many = run(
            &p,
            8,
            Disturb {
                stop_at: Some(at),
                ..Disturb::default()
            },
        );
        equal(&one, &many, &format!("the threads stop at {at}"));
        let many = run(
            &p,
            8,
            Disturb {
                fail_at: Some(at),
                ..Disturb::default()
            },
        );
        equal(&one, &many, &format!("the solve of {at} fails"));
        assert_eq!(many.threads, 8, "another thread solves it");
        let many = run(
            &p,
            8,
            Disturb {
                fail_at: Some(at),
                hasty: true,
                ..Disturb::default()
            },
        );
        equal(
            &one,
            &many,
            &format!("the solve of {at} fails, and the threads do not wait"),
        );
    }
}

/// A function that no solver can solve: the run fails as with one thread, and
/// does not hang.
#[test]
fn a_solve_that_panics() {
    let broken = |at: usize| {
        let mut p = Program::new();
        for i in 0..100 {
            let id = shows(&mut p, &format!("show{i}"), "sink.Do");
            if i == at {
                let guard = proto::Guard {
                    site: 1000,
                    outcome: proto::Outcome::True as i32,
                    ..Default::default()
                };
                let step = proto::Step {
                    op: proto::Op::Copy as i32,
                    guard: Some(guard),
                    ..Default::default()
                };
                p.funcs[id as usize].flow.steps.push(step);
            }
        }
        p
    };
    for at in [0, 50, 99] {
        let p = broken(at);
        for threads in [1, 2, 8] {
            let run = std::panic::catch_unwind(|| run(&p, threads, Disturb::default()));
            assert!(run.is_err(), "function {at} is broken, {threads} threads");
        }
    }
    run(&broken(100), 8, Disturb::default());
}

/// A variable of a function in a random program.
struct Vars {
    objects: Vec<NodeId>,
    texts: Vec<NodeId>,
    funcs: Vec<NodeId>,
}

/// Functions that call each other in any order, directly and through function
/// values. They give objects to each other, and share variables. A function is
/// a list of blocks, so a store can take away what an earlier one put there.
fn random(seed: u64, most: usize) -> Program {
    let mut r = StdRng::seed_from_u64(seed);
    let mut p = Program::new();
    let n = r.gen_range(4..most);
    let ids: Vec<u32> = (0..n).map(|f| p.declare(&format!("f{f}"))).collect();
    let fields: Vec<Content> = ["A", "B", "C"].iter().map(|f| p.field(f)).collect();
    let (part, hook) = (p.field("Part"), p.field("Hook"));
    for f in 0..n {
        let mut b = FuncBuilder::new(ids[f], &format!("f{f}"));
        let mut v = Vars {
            objects: vec![b.param(0, P), b.ret(0, P)],
            texts: vec![b.param(1, S), b.ret(1, S)],
            funcs: vec![b.param(2, F), b.ret(2, F)],
        };
        for _ in 0..3 {
            v.objects.push(b.local(P));
            v.texts.push(b.local(S));
            v.funcs.push(b.local(F));
        }
        let count = r.gen_range(1..5);
        let mut blocks: Vec<proto::Block> = Vec::new();
        // for each call the steps of its block that come before it
        let mut before: Vec<u32> = Vec::new();
        for i in 0..count {
            let mut block = proto::Block::default();
            for _ in 0..r.gen_range(2..8) {
                let (call, steps) =
                    add_random(&mut r, &mut p, &mut b, &v, f, &ids, &fields, part, hook);
                if call {
                    before.push(block.steps);
                    block.sites += 1;
                }
                block.steps += steps;
            }
            block.succs = (i + 1..count)
                .filter(|next| *next == i + 1 || r.gen_bool(0.4))
                .collect();
            blocks.push(block);
        }
        b.ordered = true;
        b.finish(&mut p);
        let flow = &mut p.funcs[ids[f] as usize].flow;
        flow.blocks = blocks;
        for (site, step) in flow.sites.iter_mut().zip(before) {
            site.step = step;
        }
    }
    p
}

/// Add one thing to the function. Is it a call, and how many steps come (after
/// the call)?
#[allow(clippy::too_many_arguments)]
fn add_random(
    r: &mut StdRng,
    p: &mut Program,
    b: &mut FuncBuilder,
    v: &Vars,
    f: usize,
    ids: &[u32],
    fields: &[Content],
    part: Content,
    hook: Content,
) -> (bool, u32) {
    let any = |r: &mut StdRng, of: &[NodeId]| of[r.gen_range(0..of.len())];
    let (o, o2) = (any(r, &v.objects), any(r, &v.objects));
    let (t, t2) = (any(r, &v.texts), any(r, &v.texts));
    let (g, g2) = (any(r, &v.funcs), any(r, &v.funcs));
    let field = fields[r.gen_range(0..fields.len())];
    // most calls go to functions behind this one, some go back
    let callee = if r.gen_bool(0.8) && f + 1 < ids.len() {
        r.gen_range(f + 1..ids.len())
    } else {
        r.gen_range(0..ids.len())
    };
    let var = format!("pkg.var{}", r.gen_range(0..4));
    let copy_results = |b: &mut FuncBuilder, out: Vec<NodeId>| {
        [o2, t2, g2]
            .into_iter()
            .zip(out)
            .for_each(|(to, from)| b.copy(from, to));
        (true, 3)
    };
    match r.gen_range(0..24) {
        0 if o != o2 => b.copy(o, o2),
        1 if t != t2 => b.copy(t, t2),
        2 if g != g2 => b.copy(g, g2),
        3..=5 => b.load(o, field, t),
        6..=8 => b.store(t, field, o),
        9 | 10 => {
            let zero = b.constant(p, "0", S);
            b.store(zero, field, o);
        }
        11 => b.load(o, part, o2),
        12 => b.store(o, part, o2),
        13 => b.load(o, hook, g),
        14 => b.store(g, hook, o),
        15 => {
            let at = b.global(p, &var, P);
            b.load(at, Content::deref(), g);
        }
        16 => {
            let (at, value) = (b.global(p, &var, P), b.func_ref(ids[callee]));
            b.store(value, Content::deref(), at);
        }
        17 => {
            let value = b.func_ref(ids[callee]);
            b.copy(value, g);
        }
        18 | 19 => {
            let callee = static_call(Callee::Func(ids[callee]));
            let out = b
                .call(Disp::Static, callee, false, &[o, t, g], &[P, S, F])
                .1;
            return copy_results(b, out);
        }
        20 => {
            let out = b.call_value(g, &[o, t, g2], &[P, S, F]).1;
            return copy_results(b, out);
        }
        21 => {
            let s = source(p, b);
            b.copy(s, t);
            return (true, 1);
        }
        22 | 23 => {
            let (c, value) = if r.gen_bool(0.5) {
                ("sink.Do", t)
            } else {
                ("log.Do", o)
            };
            let c = p.extern_callee(c);
            b.call(Disp::Static, static_call(c), false, &[value], &[]);
            return (true, 0);
        }
        _ => return (false, 0),
    }
    (false, 1)
}

#[test]
fn random_programs() {
    let (mut findings, mut passes, mut circles, mut again) = (0, 0, 0, 0);
    let (mut stopped, mut not_taken) = (0, 0);
    // a longer run: KERNEL_TEST_PROGRAMS=2000 cargo test --release random_programs
    let programs =
        std::env::var("KERNEL_TEST_PROGRAMS").map_or(60, |n| n.parse().expect("a number"));
    for seed in 0..programs {
        let p = random(seed, 24);
        let one = run(&p, 1, Disturb::default());
        for (threads, hasty) in [(2, false), (8, false), (3, true), (8, true)] {
            let many = run(
                &p,
                threads,
                Disturb {
                    hasty,
                    ..Disturb::default()
                },
            );
            equal(
                &one,
                &many,
                &format!("program {seed}, {threads} threads, hasty: {hasty}"),
            );
            if hasty {
                again += many.counts.not_taken;
            } else {
                stopped += many.counts.stopped;
                not_taken += many.counts.not_taken;
            }
        }
        findings += one.findings;
        passes += one.stats.place_passes;
        circles += one.stats.scc_rounds;
    }
    println!(
        "{findings} findings, {passes} passes over places, {circles} rounds, {again} solves again; \
         threads that wait: {stopped} stopped, {not_taken} again"
    );
    assert!(findings > 100 && passes > 60 && circles > 60 && again > 60);
}

/// The program itself: its files are equal, and a wrong number is an error.
#[test]
fn the_option_of_the_program() {
    let data = File::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/checks");
    let engine = |threads: &[&str]| {
        let out = file("json");
        let run = Command::new(env!("CARGO_BIN_EXE_flow"))
            .args(["run", "--settings", "bare"])
            .arg("--flow-ir")
            .arg(data.join("ways"))
            .arg("--catalog")
            .arg(data.join("catalog.toml"))
            .arg("--out")
            .arg(&out)
            .args([
                "--object-writes",
                "on",
                "--overwrites",
                "on",
                "--checked-places",
                "on",
            ])
            .args(["--exact-callbacks", "on", "--function-places", "on"])
            .args(threads)
            .output()
            .expect("the engine runs");
        let bytes = std::fs::read(&out).ok();
        bytes
            .iter()
            .for_each(|_| std::fs::remove_file(&out).expect("the file of this run"));
        (
            run.status.code(),
            bytes,
            String::from_utf8_lossy(&run.stderr).to_string(),
        )
    };
    let one = engine(&[]);
    assert_eq!(one.0, Some(0), "{}", one.2);
    for n in ["1", "2", "8"] {
        let many = engine(&["--threads", n]);
        assert_eq!(many.0, Some(0), "{}", many.2);
        assert!(one.1 == many.1, "--threads {n}: another file");
        assert_eq!(
            many.2.contains(&format!("{n} threads: solved")),
            n != "1",
            "{}",
            many.2
        );
    }
    for n in ["0", "-1", "all"] {
        let (code, bytes, text) = engine(&["--threads", n]);
        assert!(code != Some(0) && bytes.is_none(), "--threads {n}");
        assert!(text.contains("--threads"), "{text}");
    }
}
