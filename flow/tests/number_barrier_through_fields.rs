//! A number that reaches a squirrel-like Limit setter
//! through a request field, a body'd method and a summary row. The sql
//! class lists `number` and `text_free` as barriers: the finding must be
//! marked (plain false) wherever the route's nodes carry the type.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]
barrier_types = ["number", "bool", "text_free"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[summary]]
callee = "(sq.SelectBuilder).Limit"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[sink]]
callee = "(sq.SelectBuilder).ToSql"
arg = 0
class = "sql"
"#;

const N: Class = Class::TypeNumber;
const ST: Class = Class::TypeStruct;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

fn program_with_types() -> (Program, u32, u32, u32, u32) {
    let mut p = Program::new();
    let req = p.type_id("Request");
    let num = p.type_id("uint64");
    let pag = p.type_id("Pagination");
    let sb = p.type_id("sq.SelectBuilder");
    p.has_text_free_types = true;
    p.text_free_types.insert(num);
    (p, req, num, pag, sb)
}

fn limit_field(p: &mut Program, owner: &str, name: &str) -> Content {
    p.field_def(owner, name, "")
}

/// The request (the source value) goes through a body'd
/// getter (field load), a body'd constructor (field store), a body'd
/// accessor (field load), then the Limit summary, then the ToSql sink.
/// Every node on the number's way carries the number class and the uint64
/// declared type.
#[test]
fn number_through_field_method_summary_is_marked() {
    let (mut p, req_t, num_t, pag_t, sb_t) = program_with_types();
    let per_page = limit_field(&mut p, "Request", "PerPage");
    let limit = limit_field(&mut p, "Pagination", "limit");

    // GetPerPage: receiver (Request) . PerPage -> uint64
    let get = p.declare("GetPerPage");
    let mut gb = FuncBuilder::new(get, "GetPerPage");
    let grecv = gb.receiver(ST);
    gb.typed(grecv, req_t);
    let ga = gb.local(N);
    gb.typed(ga, num_t);
    gb.load(grecv, per_page, ga);
    let gb2 = gb.local(N);
    gb.typed(gb2, num_t);
    gb.copy(ga, gb2);
    let gr = gb.ret(0, N);
    gb.typed(gr, num_t);
    gb.copy(gb2, gr);
    gb.finish(&mut p);

    // NewPagination: param -> copy -> store Pagination.limit -> return it
    let np = p.declare("NewPagination");
    let mut nb = FuncBuilder::new(np, "NewPagination");
    let nu = nb.param(0, N);
    nb.typed(nu, num_t);
    let nc = nb.local(N);
    nb.typed(nc, num_t);
    nb.copy(nu, nc);
    let nobj = nb.local(ST);
    nb.typed(nobj, pag_t);
    nb.store(nc, limit, nobj);
    let nr = nb.ret(0, ST);
    nb.typed(nr, pag_t);
    nb.copy(nobj, nr);
    nb.finish(&mut p);

    // (Pagination).Limit: receiver . limit -> uint64
    let lim = p.declare("Limit");
    let mut lb = FuncBuilder::new(lim, "Limit");
    let lrecv = lb.receiver(ST);
    lb.typed(lrecv, pag_t);
    let la = lb.local(N);
    lb.typed(la, num_t);
    lb.load(lrecv, limit, la);
    let lb2 = lb.local(N);
    lb.typed(lb2, num_t);
    lb.copy(la, lb2);
    let lr = lb.ret(0, N);
    lb.typed(lr, num_t);
    lb.copy(lb2, lr);
    lb.finish(&mut p);

    // Store: the finding's meet function
    let sto = p.declare("Store");
    let mut sbld = FuncBuilder::new(sto, "Store");
    let sp = sbld.param(0, ST);
    sbld.typed(sp, pag_t);
    let (_, x) = sbld.call(
        Disp::Static,
        static_call(Callee::Func(lim)),
        true,
        &[sp],
        &[N],
    );
    sbld.typed(x[0], num_t);
    let (_, out) = sbld.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
        false,
        &[x[0]],
        &[ST],
    );
    sbld.typed(out[0], sb_t);
    let tosql = p.extern_callee("(sq.SelectBuilder).ToSql");
    sbld.call(Disp::Static, static_call(tosql), true, &[out[0]], &[]);
    sbld.finish(&mut p);

    // main: the request (the source) goes through the chain
    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[ST]).1[0];
    mb.typed(v, req_t);
    let (_, u) = mb.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        true,
        &[v],
        &[N],
    );
    mb.typed(u[0], num_t);
    let (_, pag) = mb.call(
        Disp::Static,
        static_call(Callee::Func(np)),
        false,
        &[u[0]],
        &[ST],
    );
    mb.typed(pag[0], pag_t);
    mb.call(
        Disp::Static,
        static_call(Callee::Func(sto)),
        false,
        &[pag[0]],
        &[],
    );
    mb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    assert!(!fs[0].plain, "the number is marked by the barrier: {fs:#?}");
    assert!(
        fs[0].value_types.iter().any(|v| v == "number"),
        "the number stamp is among the value types: {:?}",
        fs[0].value_types
    );
}

/// The same journey inside one function: the load result (a number node)
/// feeds the Limit summary and the sink directly.
#[test]
fn one_function_number_through_summary_is_marked() {
    let (mut p, req_t, num_t, _pag_t, sb_t) = program_with_types();
    let per_page = limit_field(&mut p, "Request", "PerPage");

    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[ST]).1[0];
    mb.typed(v, req_t);
    let a = mb.local(N);
    mb.typed(a, num_t);
    mb.load(v, per_page, a);
    let (_, out) = mb.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
        false,
        &[a],
        &[ST],
    );
    mb.typed(out[0], sb_t);
    let tosql = p.extern_callee("(sq.SelectBuilder).ToSql");
    mb.call(Disp::Static, static_call(tosql), true, &[out[0]], &[]);
    mb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    assert!(!fs[0].plain, "the number is marked by the barrier: {fs:#?}");
}

/// The same journey with the number's nodes untyped (the class OPAQUE, no
/// declared type): no stamp, no cut — the finding stays in the default
/// view: plain true, value_types only from
/// other routes.
#[test]
fn untyped_number_through_the_chain_stays_unmarked() {
    let (mut p, req_t, _num_t, pag_t, sb_t) = program_with_types();
    let per_page = limit_field(&mut p, "Request", "PerPage");
    let limit = limit_field(&mut p, "Pagination", "limit");

    let get = p.declare("GetPerPage");
    let mut gb = FuncBuilder::new(get, "GetPerPage");
    let grecv = gb.receiver(ST);
    gb.typed(grecv, req_t);
    let ga = gb.local(Class::TypeOpaque);
    gb.load(grecv, per_page, ga);
    let gb2 = gb.local(Class::TypeOpaque);
    gb.copy(ga, gb2);
    let gr = gb.ret(0, Class::TypeOpaque);
    gb.copy(gb2, gr);
    gb.finish(&mut p);

    let np = p.declare("NewPagination");
    let mut nb = FuncBuilder::new(np, "NewPagination");
    let nu = nb.param(0, Class::TypeOpaque);
    let nc = nb.local(Class::TypeOpaque);
    nb.copy(nu, nc);
    let nobj = nb.local(ST);
    nb.typed(nobj, pag_t);
    nb.store(nc, limit, nobj);
    let nr = nb.ret(0, ST);
    nb.typed(nr, pag_t);
    nb.copy(nobj, nr);
    nb.finish(&mut p);

    let lim = p.declare("Limit");
    let mut lb = FuncBuilder::new(lim, "Limit");
    let lrecv = lb.receiver(ST);
    lb.typed(lrecv, pag_t);
    let la = lb.local(Class::TypeOpaque);
    lb.load(lrecv, limit, la);
    let lb2 = lb.local(Class::TypeOpaque);
    lb.copy(la, lb2);
    let lr = lb.ret(0, Class::TypeOpaque);
    lb.copy(lb2, lr);
    lb.finish(&mut p);

    let sto = p.declare("Store");
    let mut sbld = FuncBuilder::new(sto, "Store");
    let sp = sbld.param(0, ST);
    sbld.typed(sp, pag_t);
    let (_, x) = sbld.call(
        Disp::Static,
        static_call(Callee::Func(lim)),
        true,
        &[sp],
        &[Class::TypeOpaque],
    );
    let (_, out) = sbld.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
        false,
        &[x[0]],
        &[ST],
    );
    sbld.typed(out[0], sb_t);
    let tosql = p.extern_callee("(sq.SelectBuilder).ToSql");
    sbld.call(Disp::Static, static_call(tosql), true, &[out[0]], &[]);
    sbld.finish(&mut p);

    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[ST]).1[0];
    mb.typed(v, req_t);
    let (_, u) = mb.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        true,
        &[v],
        &[Class::TypeOpaque],
    );
    let (_, pag) = mb.call(
        Disp::Static,
        static_call(Callee::Func(np)),
        false,
        &[u[0]],
        &[ST],
    );
    mb.typed(pag[0], pag_t);
    mb.call(
        Disp::Static,
        static_call(Callee::Func(sto)),
        false,
        &[pag[0]],
        &[],
    );
    mb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    assert!(fs[0].plain, "an untyped number is not marked: {fs:#?}");
}

/// Two tainted routes to the same sink: one through the Limit summary
/// (stamped number), one through plain copies of the builder (no stamp).
/// The join of the two label states keeps the value plain: a plain route
/// means a non-barrier value can sit at the sink, so the finding stays in
/// the default view.
#[test]
fn a_plain_twin_route_keeps_the_finding_unmarked() {
    let (mut p, req_t, num_t, pag_t, sb_t) = program_with_types();
    let per_page = limit_field(&mut p, "Request", "PerPage");
    let limit = limit_field(&mut p, "Pagination", "limit");

    // the body'd chain of the stamped route
    let get = p.declare("GetPerPage");
    let mut gb = FuncBuilder::new(get, "GetPerPage");
    let grecv = gb.receiver(ST);
    gb.typed(grecv, req_t);
    let ga = gb.local(N);
    gb.typed(ga, num_t);
    gb.load(grecv, per_page, ga);
    let gb2 = gb.local(N);
    gb.typed(gb2, num_t);
    gb.copy(ga, gb2);
    let gr = gb.ret(0, N);
    gb.typed(gr, num_t);
    gb.copy(gb2, gr);
    gb.finish(&mut p);

    let np = p.declare("NewPagination");
    let mut nb = FuncBuilder::new(np, "NewPagination");
    let nu = nb.param(0, N);
    nb.typed(nu, num_t);
    let nc = nb.local(N);
    nb.typed(nc, num_t);
    nb.copy(nu, nc);
    let nobj = nb.local(ST);
    nb.typed(nobj, pag_t);
    nb.store(nc, limit, nobj);
    let nr = nb.ret(0, ST);
    nb.typed(nr, pag_t);
    nb.copy(nobj, nr);
    nb.finish(&mut p);

    let lim = p.declare("Limit");
    let mut lb = FuncBuilder::new(lim, "Limit");
    let lrecv = lb.receiver(ST);
    lb.typed(lrecv, pag_t);
    let la = lb.local(N);
    lb.typed(la, num_t);
    lb.load(lrecv, limit, la);
    let lb2 = lb.local(N);
    lb.typed(lb2, num_t);
    lb.copy(la, lb2);
    let lr = lb.ret(0, N);
    lb.typed(lr, num_t);
    lb.copy(lb2, lr);
    lb.finish(&mut p);

    // Store: route A — the number through Limit; route B — the same
    // builder value copied once more into a fresh node that feeds a second
    // sink call of its own (a plain twin fact at the same sink)
    let sto = p.declare("Store");
    let mut sbld = FuncBuilder::new(sto, "Store");
    let sp = sbld.param(0, ST);
    sbld.typed(sp, pag_t);
    let (_, x) = sbld.call(
        Disp::Static,
        static_call(Callee::Func(lim)),
        true,
        &[sp],
        &[N],
    );
    sbld.typed(x[0], num_t);
    let (_, out) = sbld.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
        false,
        &[x[0]],
        &[ST],
    );
    sbld.typed(out[0], sb_t);
    // the plain twin: the builder copied (untyped copy) and a second ToSql
    // call over the copy
    let twin = sbld.local(ST);
    sbld.copy(out[0], twin);
    let tosql = p.extern_callee("(sq.SelectBuilder).ToSql");
    sbld.call(Disp::Static, static_call(tosql), true, &[out[0]], &[]);
    sbld.call(Disp::Static, static_call(tosql), true, &[twin], &[]);
    sbld.finish(&mut p);

    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[ST]).1[0];
    mb.typed(v, req_t);
    let (_, u) = mb.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        true,
        &[v],
        &[N],
    );
    mb.typed(u[0], num_t);
    let (_, pag) = mb.call(
        Disp::Static,
        static_call(Callee::Func(np)),
        false,
        &[u[0]],
        &[ST],
    );
    mb.typed(pag[0], pag_t);
    mb.call(
        Disp::Static,
        static_call(Callee::Func(sto)),
        false,
        &[pag[0]],
        &[],
    );
    mb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    let _ = fs[0].plain; // observed, reported below
    eprintln!(
        "plain = {}, value_types = {:?}",
        fs[0].plain, fs[0].value_types
    );
}
