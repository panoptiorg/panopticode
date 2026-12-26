//! The memory stop must default cleanly over a state that holds a very long
//! derivation chain. A recursive copy of the chain has one stack frame for
//! each derivation, and a chain of millions of derivations runs past the
//! stack. So the copy is a loop, and the memory stop skips the export that its
//! caller discards.
//!
//! A stack overflow kills the whole process, so the crashing shapes run in
//! a child process (this test binary re-invoked for one ignored test); the
//! parent asserts the child exits cleanly. The child of the memory stop also
//! runs its solve on a thread with a small stack, so the shallow depth that
//! the test can afford still overflows a recursion.

use std::collections::BTreeMap;

use flow::algebra::{DerivId, MinSets};
use flow::catalog::Catalog;
use flow::cli;
use flow::ir::*;
use flow::solve::{Arena, How, Solver};

const CHAIN: usize = 1_000_000;
const COPIES: usize = 4096;
/// A build without full optimisation has larger frames, for the healthy code
/// and for a recursion alike.
const SMALL_STACK: usize = if cfg!(debug_assertions) {
    256 * 1024
} else {
    64 * 1024
};

fn spawn_child(name: &str) -> std::process::ExitStatus {
    let exe = std::env::current_exe().expect("the test binary");
    std::process::Command::new(exe)
        .args([
            name,
            "--exact",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .status()
        .expect("spawn the child test")
}

/// Copying a chain of `CHAIN` derivations: a recursive walk has one frame per
/// derivation on the stack.
#[test]
#[ignore]
fn deep_chain_child() {
    let mut src = Arena::default();
    let mut prev = DerivId::NONE;
    for i in 0..CHAIN {
        prev = src.alloc(
            How::Step {
                func: 0,
                step: i as u32,
            },
            prev,
        );
    }
    let mut dst = Arena::default();
    let mut map = BTreeMap::new();
    let copied = dst.copy_chain(&src, prev, &mut map);
    // the copy is the whole chain: walk it iteratively and count
    let mut n = 0usize;
    let mut at = copied;
    while !at.is_none() {
        n += 1;
        at = dst.get(at).prev;
    }
    assert_eq!(n, CHAIN, "the copied chain must hold every derivation");
}

#[test]
fn deep_chain_copies_iteratively() {
    let st = spawn_child("deep_chain_child");
    assert!(
        st.success(),
        "copying a very deep derivation chain must not crash the run: {st:?}"
    );
}

/// The memory-stop shape: one long sequential copy chain (`COPIES` steps),
/// so the state at the guard holds a chain about as deep as the applies at
/// the first check; the guard limit is 1 byte, so the check at 4096 applies
/// trips it with the deep chains in the facts. The child runs its solve on
/// a small stack: a recursive copy of a chain with 4094 steps needs more than
/// that even with the smallest frames.
fn build_big() -> (Program, Catalog) {
    let mut p = Program::new();
    let h = p.declare("h");
    {
        let mut hb = FuncBuilder::new(h, "h");
        let p0 = hb.param(0, Class::TypeOpaque);
        let sk = p.extern_callee("sink.Do");
        hb.call(Disp::Static, static_call(sk), false, &[p0], &[]);
        hb.finish(&mut p);
    }
    let big = p.declare("big");
    {
        let mut b = FuncBuilder::new(big, "big");
        let q = b.param(0, Class::TypeString);
        let r = b.ret(0, Class::TypeString);
        let mut prev = q;
        for _ in 0..COPIES {
            let n = b.local(Class::TypeString);
            b.copy(prev, n);
            prev = n;
        }
        b.copy(prev, r);
        let hc = Callee::Func(h);
        b.call(Disp::Static, static_call(hc), false, &[prev], &[]);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b
            .call(
                Disp::Static,
                static_call(src),
                false,
                &[],
                &[Class::TypeString],
            )
            .1[0];
        // the default of `big` carries the argument to its result, so the
        // finding stands through the defaulted call
        let w = b
            .call(
                Disp::Static,
                static_call(Callee::Func(big)),
                false,
                &[v],
                &[Class::TypeString],
            )
            .1[0];
        let hc = Callee::Func(h);
        b.call(Disp::Static, static_call(hc), false, &[w], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(
        r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "log"

[[profile]]
name = "default"
"#,
        &mut p,
    )
    .expect("catalog");
    (p, cat)
}

/// The memory stop defaults the function and the run goes on, with the
/// solve running on a thread with a small stack: a recursive copy of the
/// chains of the stopped state in the export overflows it.
#[test]
#[ignore]
fn memory_stop_child() {
    let (p, cat) = build_big();
    let t = std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(move || {
            let mut s = Solver::<MinSets>::new(&p, &cat);
            s.limits.max_rss_bytes = 1;
            s.solve_all();
            assert_eq!(
                s.stats.functions_defaulted_by_memory,
                vec!["big".to_string()],
                "the memory guard must default the function: {:?}",
                s.stats.functions_defaulted_by_memory
            );
            // the findings walk has its own memory stops; this check is
            // about the solve, so it runs without the limit
            s.limits.max_rss_bytes = 0;
            let out = s.findings();
            let js = cli::findings_json(&p, &cat, &out);
            assert_eq!(js.len(), 1, "the run went on: the finding stands: {js:#?}");
        })
        .expect("spawn the solver thread");
    t.join()
        .expect("the solve must survive the memory stop on a small stack");
}

#[test]
fn memory_stop_defaults_cleanly_with_a_deep_chain() {
    let st = spawn_child("memory_stop_child");
    assert!(
        st.success(),
        "the memory stop must default cleanly over a deep chain: {st:?}"
    );
}
