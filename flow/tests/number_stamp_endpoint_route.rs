//! The number-stamp route, with every node typed the way the frontend
//! reports it, and the rows of a SQL builder.
//!
//! The route: an endpoint parameter (the whole request struct) -> a
//! getter on the receiver that loads the request field (the value
//! crosses the summary at the field path) -> a constructor (param 1,
//! field store) -> a second function that takes *Pagination as a param,
//! reads .limit through an accessor on the receiver, feeds the Limit
//! summary row, then a body'd query wrapper takes the builder as
//! param 2 and the sink fires inside it. The request struct is NOT
//! text-free; uint64 and Pagination are.
//!
//! The catalog rows: Limit moves the receiver to the
//! result AND the first argument into the result content {"sql_text"};
//! Offset moves the receiver to the result. The sink reads the
//! {"sql_text"} content of the receiver.
//!
//! What the tests prove:
//! - the number value keeps its number stamp along the route, so the
//!   number barrier marks the finding (plain false);
//! - a string value through the same rows has no barrier, so its
//!   finding stays plain;
//! - when a second caller hands the same wrapper a builder whose
//!   {"sql_text"} holds a tainted value with no stamp, the wrapper's
//!   shared join must not wash the number stamp off the first caller's
//!   chain.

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
endpoint = "grpc"
kind = "t"

[[summary]]
callee = "(sq.SelectBuilder).Limit"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(sq.SelectBuilder).Limit"
from = "Arg(1)"
to = 'Return(0).{"sql_text"}'
flow = "value"

[[summary]]
callee = "(sq.SelectBuilder).Offset"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(sq.SelectBuilder).OrderBy"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(sq.SelectBuilder).OrderBy"
from = "Arg(1).[]"
to = 'Return(0).{"sql_text"}'
flow = "value"

[[sink]]
callee = "(sq.SelectBuilder).ToSql"
arg = 0
path = '{"sql_text"}'
class = "sql"
"#;

const S: Class = Class::TypeString;
const N: Class = Class::TypeNumber;
const ST: Class = Class::TypeStruct;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The full route, every node typed the way the frontend reports it.
/// `vc` is the class of the flowing value: number or
/// string (the twin without a barrier); `vt` is the declared type of
/// the value nodes. A type that holds a string value cannot be
/// text-free, so the twin keeps both types out of the text-free set.
/// `plain_caller` adds a second endpoint that hands the same query
/// wrapper a builder whose {"sql_text"} holds a tainted string.
fn program_with(vc: Class, vt: &str, tf_num: bool, plain_caller: bool, order_by: bool) -> Program {
    let mut p = Program::new();
    let req_t = p.type_id("Request");
    let val_t = p.type_id(vt);
    let str_t = p.type_id("string");
    let pag_t = p.type_id("Pagination");
    let sb_t = p.type_id("sq.SelectBuilder");
    p.has_text_free_types = tf_num;
    if tf_num {
        // the value type and Pagination are text-free; the request
        // message is not among the text-free types
        p.text_free_types.insert(val_t);
        p.text_free_types.insert(pag_t);
    }
    let per_page = p.field_def("Request", "PerPage", "");
    let label = p.field_def("Request", "Label", "");
    let limit = p.field_def("Pagination", "limit", "");

    // GetPerPage: the getter loads .PerPage from the receiver into the
    // value class
    let get = p.declare("GetPerPage");
    let mut gb = FuncBuilder::new(get, "GetPerPage");
    let grecv = gb.receiver(ST);
    gb.typed(grecv, req_t);
    let ga = gb.local(vc);
    gb.typed(ga, val_t);
    gb.load(grecv, per_page, ga);
    let gb2 = gb.local(vc);
    gb.typed(gb2, val_t);
    gb.copy(ga, gb2);
    let gr = gb.ret(0, vc);
    gb.typed(gr, val_t);
    gb.copy(gb2, gr);
    gb.finish(&mut p);

    // GetLabel: a getter that returns a string field of the request
    let getl = p.declare("GetLabel");
    let mut hb = FuncBuilder::new(getl, "GetLabel");
    let hrecv = hb.receiver(ST);
    hb.typed(hrecv, req_t);
    let ha = hb.local(S);
    hb.typed(ha, str_t);
    hb.load(hrecv, label, ha);
    let hb2 = hb.local(S);
    hb.typed(hb2, str_t);
    hb.copy(ha, hb2);
    let hr = hb.ret(0, S);
    hb.typed(hr, str_t);
    hb.copy(hb2, hr);
    hb.finish(&mut p);

    // NewPagination: the constructor copies param 1 and stores it into
    // Pagination.limit
    let np = p.declare("NewPagination");
    let mut nb = FuncBuilder::new(np, "NewPagination");
    let nd = nb.param(0, ST);
    nb.typed(nd, sb_t);
    let nu = nb.param(1, vc);
    nb.typed(nu, val_t);
    let nc = nb.local(vc);
    nb.typed(nc, val_t);
    nb.copy(nu, nc);
    let nobj = nb.local(ST);
    nb.typed(nobj, pag_t);
    nb.store(nc, limit, nobj);
    let nr = nb.ret(0, ST);
    nb.typed(nr, pag_t);
    nb.copy(nobj, nr);
    nb.finish(&mut p);

    // (*Pagination).Limit: the accessor loads .limit from the receiver
    // into the value class
    let lim = p.declare("Limit");
    let mut lb = FuncBuilder::new(lim, "Limit");
    let lrecv = lb.receiver(ST);
    lb.typed(lrecv, pag_t);
    let la = lb.local(vc);
    lb.typed(la, val_t);
    lb.load(lrecv, limit, la);
    let lb2 = lb.local(vc);
    lb.typed(lb2, val_t);
    lb.copy(la, lb2);
    let lr = lb.ret(0, vc);
    lb.typed(lr, val_t);
    lb.copy(lb2, lr);
    lb.finish(&mut p);

    // SelectxWithCount: the body'd wrapper; the builder arrives as
    // param 2 and the sink fires inside it.
    let tosql = p.extern_callee("(sq.SelectBuilder).ToSql");
    let sel = p.declare("SelectxWithCount");
    let mut wb = FuncBuilder::new(sel, "SelectxWithCount");
    let w0 = wb.param(0, ST);
    wb.typed(w0, req_t);
    let w1 = wb.param(1, ST);
    wb.typed(w1, req_t);
    let w2 = wb.param(2, ST);
    wb.typed(w2, sb_t);
    wb.call(Disp::Static, static_call(tosql), true, &[w2], &[]);
    wb.finish(&mut p);

    // Storage.ListClientMarks: the Pagination arrives as
    // param 1 (after the receiver), Limit() reads it through the
    // receiver, the Limit summary rows move the number onto the builder
    // (whole, and into {"sql_text"}), Offset moves the builder on, the
    // wrapper takes it as param 2.
    let sto = p.declare("StorageListClientMarks");
    let mut sbld = FuncBuilder::new(sto, "StorageListClientMarks");
    let srecv = sbld.receiver(ST);
    sbld.typed(srecv, sb_t);
    let sfilter = sbld.param(0, ST);
    sbld.typed(sfilter, req_t);
    let sp = sbld.param(1, ST);
    sbld.typed(sp, pag_t);
    let (sl, x) = sbld.call(
        Disp::Static,
        static_call(Callee::Func(lim)),
        true,
        &[sp],
        &[vc],
    );
    sbld.typed(x[0], val_t);
    let _ = sl;
    let seed = sbld.local(ST);
    sbld.typed(seed, sb_t);
    let (_, b1) = sbld.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
        true,
        &[seed, x[0]],
        &[ST],
    );
    sbld.typed(b1[0], sb_t);
    let (_, b2) = sbld.call(
        Disp::Static,
        static_call(p.extern_callee("(sq.SelectBuilder).Offset")),
        true,
        &[b1[0]],
        &[ST],
    );
    sbld.typed(b2[0], sb_t);
    // the order-by columns: a tainted string enters the same {"sql_text"}
    // content of the builder through the OrderBy row
    let mut out = b2[0];
    if order_by {
        let (_, stv) = sbld.call(
            Disp::Static,
            static_call(Callee::Func(getl)),
            true,
            &[sfilter],
            &[S],
        );
        sbld.typed(stv[0], str_t);
        let (_, b3) = sbld.call(
            Disp::Static,
            static_call(p.extern_callee("(sq.SelectBuilder).OrderBy")),
            true,
            &[b2[0], stv[0]],
            &[ST],
        );
        sbld.typed(b3[0], sb_t);
        out = b3[0];
    }
    sbld.call(
        Disp::Static,
        static_call(Callee::Func(sel)),
        false,
        &[sfilter, sp, out],
        &[],
    );
    sbld.finish(&mut p);

    // the endpoint: the request param flows through the
    // getter, the constructor, and into Storage.ListClientMarks.
    let ep = p.declare("ImplListClientMarks");
    let mut eb = FuncBuilder::new(ep, "ImplListClientMarks");
    let req = eb.param(0, ST);
    eb.typed(req, req_t);
    eb.endpoint("grpc", &[0]);
    let (_, u) = eb.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        true,
        &[req],
        &[vc],
    );
    eb.typed(u[0], val_t);
    let db = eb.local(ST);
    eb.typed(db, sb_t);
    let (_, pag) = eb.call(
        Disp::Static,
        static_call(Callee::Func(np)),
        false,
        &[db, u[0]],
        &[ST],
    );
    eb.typed(pag[0], pag_t);
    eb.call(
        Disp::Static,
        static_call(Callee::Func(sto)),
        true,
        &[db, req, pag[0]],
        &[],
    );
    eb.finish(&mut p);

    if plain_caller {
        // a second endpoint: a tainted string reaches the same wrapper
        // through the same Limit rows, with no stamp on it
        let ep2 = p.declare("ImplOtherList");
        let mut ob = FuncBuilder::new(ep2, "ImplOtherList");
        let oreq = ob.param(0, ST);
        ob.typed(oreq, req_t);
        ob.endpoint("grpc", &[0]);
        let (_, s) = ob.call(
            Disp::Static,
            static_call(Callee::Func(getl)),
            true,
            &[oreq],
            &[S],
        );
        ob.typed(s[0], str_t);
        let oseed = ob.local(ST);
        ob.typed(oseed, sb_t);
        let (_, ob1) = ob.call(
            Disp::Static,
            static_call(p.extern_callee("(sq.SelectBuilder).Limit")),
            true,
            &[oseed, s[0]],
            &[ST],
        );
        ob.typed(ob1[0], sb_t);
        ob.call(
            Disp::Static,
            static_call(Callee::Func(sel)),
            false,
            &[oreq, oreq, ob1[0]],
            &[],
        );
        ob.finish(&mut p);
    }

    p.seal();
    p
}

#[test]
fn typed_number_route_is_marked() {
    let p = program_with(N, "uint64", true, false, false);
    let mut p = p;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    assert!(
        !fs[0].plain,
        "the typed number is marked by the barrier: {fs:#?}"
    );
}

/// The twin: the same rows carry a string; no barrier applies, so the
/// finding stays plain.
#[test]
fn string_through_same_rows_stays_plain() {
    let p = program_with(S, "string", false, false, false);
    let mut p = p;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the finding stands: {fs:#?}");
    assert!(fs[0].plain, "a string has no barrier: {fs:#?}");
}

/// A second caller hands the same wrapper a builder that carries a
/// tainted value with no stamp. The wrapper's shared join must not wash
/// the number stamp off the first caller's chain.
#[test]
fn plain_caller_does_not_wash_the_stamp() {
    let p = program_with(N, "uint64", true, true, false);
    let mut p = p;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    let num = fs
        .iter()
        .find(|f| f.key.contains("ImplListClientMarks"))
        .expect("the number finding stands");
    assert!(
        !num.plain,
        "the plain caller must not wash the number stamp: {fs:#?}"
    );
}

/// The order-by columns: a tainted string enters the same {"sql_text"}
/// content through the OrderBy row and joins the number fact at one
/// key. The join of a plain chain and a stamped chain must not report
/// the stamped chain as a plain finding: a finding may be plain only
/// when no route on it claims a barrier stamp.
///
/// A facts map with one row per key would join the two chains (the join
/// keeps only the stamps both chains clear), so the number chain would be
/// reported plain with the number stamp still in its value_types. One row
/// per key is what this engine holds, so the two chains join; the
/// finding-level route replay will separate them.
#[ignore = "one row per key joins the two chains; the finding-level route replay will separate them"]
#[test]
fn order_by_string_does_not_wash_the_stamp() {
    let p = program_with(N, "uint64", true, false, true);
    let mut p = p;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    let num = fs
        .iter()
        .find(|f| f.key.contains("ImplListClientMarks"))
        .expect("the finding stands");
    let washed = num.plain && num.value_types.iter().any(|t| t == "number");
    assert!(
        !washed,
        "a plain finding must not claim a barrier stamp: {fs:#?}"
    );
}
