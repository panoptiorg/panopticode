//! The findings writer streams: the writer form of one finding stands in memory
//! at a time. The string tables and the hop table stand for the whole write and
//! stay small when the findings share their strings.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering};

static CUR: AtomicI64 = AtomicI64::new(0);
static PEAK: AtomicI64 = AtomicI64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let c = CUR.fetch_add(l.size() as i64, Ordering::Relaxed) + l.size() as i64;
            PEAK.fetch_max(c, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size() as i64, Ordering::Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            let c = CUR.fetch_add(n as i64 - l.size() as i64, Ordering::Relaxed)
                + (n as i64 - l.size() as i64);
            PEAK.fetch_max(c, Ordering::Relaxed);
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Hop, HopKind};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "out.src"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "out.sink"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// One function with one call site: enough for the findings to point at.
fn program() -> Program {
    let mut p = Program::new();
    let src = match p.extern_callee("out.src") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let sink = match p.extern_callee("out.sink") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let v = b.local(Class::TypeString);
    b.call(
        Disp::Static,
        vec![Candidate {
            callee: Callee::Extern(src),
            recv_type: 0,
        }],
        false,
        &[v],
        &[Class::TypeString],
    );
    let o = b.local(Class::TypeString);
    b.copy(v, o);
    b.call(
        Disp::Static,
        vec![Candidate {
            callee: Callee::Extern(sink),
            recv_type: 0,
        }],
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    p
}

fn hop(i: usize) -> Hop {
    Hop {
        kind: HopKind::Step,
        func: "useThing".into(),
        fid: u32::MAX,
        depth: 0,
        text: format!("step {i} the value moves one step on").into(),
        step: None,
        site: None,
        callee: None,
        input: "Param(0)".into(),
        output: "Return(0)".into(),
        path: "".into(),
        rule: None,
        arg_res: None,
        cut: None,
        cut_pair: None,
    }
}

fn finding(p: &Program, n_hops: usize) -> Finding {
    Finding {
        owner: 0,
        source_rule: 0,
        source_site: p.site_gid(0, 0),
        source_param: 0,
        sink_rule: 0,
        sink_class: "sql".into(),
        sink_site: p.site_gid(0, 0),
        sink_arg: 0,
        kinds: 1,
        tier: 2,
        guesses: Vec::new(),
        guess_sets: Vec::new(),
        guess_sets_truncated: false,
        reached_from_entry: false,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        widened_only: false,
        covered_by: None,
        also_sources: Vec::new(),
        alternatives: Vec::new(),
        sink_callees: Vec::new(),
        behind_typed: false,
        route_passes: true,
        remote_result: false,
        callback_result: false,
        route: (0..n_hops).map(hop).map(std::rc::Rc::new).collect(),
    }
}

fn findings(p: &Program, n: usize, n_hops: usize) -> Vec<Finding> {
    (0..n).map(|_| finding(p, n_hops)).collect()
}

/// One test so the counting allocator sees one stream of allocations.
#[test]
fn writer_bytes_equal_and_memory_bounded() {
    let dir = std::env::temp_dir();
    let p = program();
    let cat = {
        let mut q = p.clone();
        Catalog::parse(CAT, &mut q).expect("catalog")
    };

    // (a) the file is the version 2 form: one compact object with the
    // format, the version, the tables and the findings; the streamed
    // bytes are the same as the eager conversion serialised compactly.
    // `expand-findings` writes back the version 1 array, and its bytes
    // are the same as the eager version 1 conversion (plus the newline).
    {
        let fs = findings(&p, 50, 4);
        let path = dir.join("o_writer_stream.json");
        let path = path.to_str().unwrap();
        flow::cli::write_findings_json(path, &p, &cat, &fs).expect("write");
        let got = std::fs::read(path).expect("read back");
        let doc: flow::cli::V2Doc = serde_json::from_slice(&got).expect("parse v2");
        assert_eq!(doc.files.len(), 1);
        assert_eq!(doc.functions.len(), 1);
        let v1 = flow::cli::v2_to_v1_findings(&doc).expect("expand");
        let mut eager_v1 = serde_json::to_vec_pretty(&v1).expect("serde");
        eager_v1.push(b'\n');
        let eager = flow::cli::findings_json(&p, &cat, &fs);
        let mut eager_bytes = serde_json::to_vec_pretty(&eager).expect("serde");
        eager_bytes.push(b'\n');
        assert_eq!(eager_v1, eager_bytes, "the expand bytes differ");
        // compact: one line, no pretty whitespace, smaller than version 1
        assert!(got[0] == b'{');
        assert!(
            !got[..got.len() - 1].contains(&b'\n'),
            "the file is pretty, not compact"
        );
        assert!(
            got.windows(2).all(|w| w != b": " && w != b", "),
            "the file has pretty spacing"
        );
        assert!(got.len() < eager_bytes.len(), "v2 is not smaller than v1");
        assert_eq!(got[got.len() - 1], b'\n');
    }

    // (b) the memory of the writer does not grow with N: during the write
    // of N findings (8 hops each) the live bytes stay within a bound that
    // the tables, one writer form and the buffer cover — holding every
    // writer form of 100 000 findings (about a third of a gigabyte) would
    // break it. The findings here share their strings, so the tables stay
    // small; the per-finding texts differ, so the writer forms differ.
    for (n, bound_mb) in [(2_000usize, 32u64), (100_000, 32)] {
        let fs = findings(&p, n, 8);
        let path = dir.join(format!("o_writer_mem_{n}.json"));
        let path = path.to_str().unwrap().to_string();
        CUR.store(0, Ordering::Relaxed);
        PEAK.store(0, Ordering::Relaxed);
        let (ser_ns, file_ns, bytes, _peak_elem) =
            flow::cli::write_findings_json(&path, &p, &cat, &fs).expect("write");
        let peak = PEAK.load(Ordering::Relaxed);
        eprintln!(
            "n={n}: peak_live_bytes={} ({} MB) ser={ser_ns}ns file={file_ns}ns bytes={bytes}",
            peak,
            peak >> 20
        );
        assert!(
            peak <= (bound_mb << 20) as i64,
            "the writer held {peak} live bytes (over {bound_mb} MB) for n={n}"
        );
        // the file is one compact object with N findings; the findings
        // here share their 8 hops, so the hop table holds 8 records —
        // the route of every finding is 8 indices into it
        let text = std::fs::read_to_string(&path).expect("read back");
        assert!(
            text.starts_with(&format!(
                "{{\"format\":\"flow-findings\",\"version\":{},",
                flow::cli::FINDINGS_VERSION
            )),
            "the file is not the compact findings object"
        );
        let doc: flow::cli::V2Doc = serde_json::from_str(&text).expect("parse back");
        assert_eq!(doc.findings.len(), n);
        assert_eq!(
            doc.hops.len(),
            8,
            "the hop table holds each distinct hop once"
        );
        eprintln!(
            "n={n}: hop table records {} ({} bytes of the {} file), string tables {} + {} + {}",
            doc.hops.len(),
            serde_json::to_vec(&doc.hops).unwrap().len(),
            bytes,
            doc.files.len(),
            doc.functions.len(),
            doc.strings.len()
        );
        for f in &doc.findings {
            assert_eq!(f.11.len(), 8);
            assert!(f.11.iter().all(|i| (*i as usize) < doc.hops.len()));
        }
    }
}
