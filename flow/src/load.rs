//! Read a Flow IR directory into a `Program`, and check what the solver
//! relies on. The names of functions, the callee names and candidates of
//! call sites, and the endpoints all come from the Flow IR.

use crate::contract;
use crate::ir::{
    content_of, Callee, Candidate, EndpointInfo, Func, Language, ParamPart, Program, SiteInfo,
};
use crate::proto::{
    self, content::C, BodyState, Dispatch, FactKind, FlowPackage, NodeKind, Op, Outcome,
};
use prost::Message;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// Why a Flow IR directory cannot be used.
#[derive(Debug)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

fn err<T>(msg: String) -> Result<T, LoadError> {
    Err(LoadError(msg))
}

/// Fact kinds that the solver needs. A package that does not list one of
/// them was not analysed for it, and "no fact" would read as "no flow".
const REQUIRED: [FactKind; 15] = [
    FactKind::FactTypes,
    FactKind::FactResultComponents,
    FactKind::FactStoreLoad,
    FactKind::FactSame,
    FactKind::FactClears,
    FactKind::FactGuards,
    FactKind::FactConsts,
    FactKind::FactFuncRefs,
    FactKind::FactMapKeys,
    FactKind::FactGlobals,
    FactKind::FactFunctions,
    FactKind::FactCallTargets,
    FactKind::FactEndpoints,
    FactKind::FactStructPointers,
    FactKind::FactImplements,
];

/// The schema version that this loader reads.
pub const SCHEMA_VERSION: u32 = 1;

/// A type as the solver compares it: without pointer stars, so that `*T` and
/// `T` are one receiver type.
pub(crate) fn norm_type(t: &str) -> &str {
    t.trim_start_matches('*')
}

fn files_of(dir: &Path) -> Result<Vec<String>, LoadError> {
    let rd = std::fs::read_dir(dir).map_err(|e| LoadError(format!("{}: {e}", dir.display())))?;
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".pb"))
        .collect();
    names.sort();
    Ok(names)
}

/// The repo id of one Flow IR directory: the first line of the file
/// `repo-id` in it when that file exists, else the directory's base name.
///
/// Why: the base name is a stable name for a repository that is checked
/// out or extracted under its own name, and it does not depend on the
/// order in which the dirs are given. A dir whose base name is not the
/// repo's canonical name (a copy, a temp dir) states its id in the
/// `repo-id` file instead.
pub fn repo_id_of(dir: &Path) -> Result<String, LoadError> {
    let marker = dir.join("repo-id");
    if let Ok(text) = std::fs::read_to_string(&marker) {
        let line = text.lines().next().unwrap_or("").trim();
        if line.is_empty() {
            return err(format!(
                "{}: the repo-id file names no repository",
                marker.display()
            ));
        }
        return Ok(line.to_string());
    }
    match dir.file_name().and_then(|n| n.to_str()) {
        Some(name) => Ok(name.to_string()),
        None => err(format!(
            "{}: the directory has no name for the repo id",
            dir.display()
        )),
    }
}

fn read<M: Message + Default>(path: &Path) -> Result<M, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError(format!("{}: {e}", path.display())))?;
    M::decode(bytes.as_slice()).map_err(|e| LoadError(format!("{}: {e}", path.display())))
}

fn check_manifest(pkg: &FlowPackage, file: &str) -> Result<bool, LoadError> {
    let Some(m) = &pkg.manifest else {
        return err(format!("{file}: no manifest"));
    };
    if m.schema_version != SCHEMA_VERSION {
        return err(format!(
            "{file}: schema version {} (this loader reads {SCHEMA_VERSION})",
            m.schema_version
        ));
    }
    let mut have = Vec::new();
    for raw in &m.facts {
        match FactKind::try_from(*raw) {
            Ok(k) if k != FactKind::FactUnspecified => have.push(k),
            _ => {
                return err(format!(
                    "{file}: manifest names an unknown fact kind ({raw})"
                ))
            }
        }
    }
    for need in REQUIRED {
        if !have.contains(&need) {
            return err(format!(
                "{file}: manifest lacks fact kind {}",
                need.as_str_name()
            ));
        }
    }
    // FACT_DECL_TYPES is optional: without it the steps carry no decl
    // types and a field (property) row can never match. The count says how
    // many packages of the run are in that case.
    Ok(!have.contains(&FactKind::FactDeclTypes))
}

/// The remap of a package's tables into the program's tables.
struct Remap {
    types: Vec<u32>,
    fields: Vec<u32>,
    consts: Vec<u32>,
    /// The string table of the package: names, files, endpoint kinds.
    strings: Vec<String>,
    /// The callee table of the package, with the receiver type remapped.
    callees: Vec<CalleeEntry>,
}

/// A callee candidate as the package states it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct CalleeEntry {
    iid: String,
    symbol: String,
    /// Index into the program's type table; 0 for a plain function.
    receiver_type: u32,
}

/// What the loader reads from a call site that depends on the tables of its
/// package: the callee name as written, and the callee candidates. `closed`
/// is the site's own statement that the targets are every function the
/// call can reach (an empty target list then reaches no function).
#[derive(Clone, Debug, Eq, PartialEq)]
struct RawSite {
    callee: String,
    targets: Vec<CalleeEntry>,
    closed: bool,
    stated: bool,
    remote: bool,
    like: Option<String>,
    /// The contract that the name of the callee ends with. A callee without code in the program has it in its name too.
    contract: String,
}

/// The name of the callee, as the rows of the catalog name it. The streams of two methods can have one type, so the
/// name of a call that sends a message into a stream ends with the method: `(pkg.Stream).Send to /pkg.Service/Method`.
/// One function of an HTTP client sends the requests of all contracts: `fetch to http:GET /users/{}`.
fn callee_name(site: &proto::Site, strings: &[String]) -> String {
    let callee = &strings[site.callee as usize];
    let contract = &strings[site.rpc as usize];
    match site.sends && site.rpc != 0 || contract::kind(contract).is_some() {
        true => contract::call_name(
            callee,
            &contract::with_host(contract, &strings[site.host as usize]),
        ),
        false => callee.clone(),
    }
}

fn check_function(f: &proto::FlowFunction, file: &str, remap: &Remap) -> Result<(), LoadError> {
    let n = f.nodes.len() as u32;
    let ns = f.sites.len() as u32;
    let at = |what: &str, i: u32, bound: u32| -> Result<(), LoadError> {
        if i >= bound {
            return err(format!(
                "{file}: function {}: {what} refers to {i}, but there are {bound}",
                f.iid
            ));
        }
        Ok(())
    };
    let ns_strings = remap.strings.len() as u32;
    at("symbol", f.symbol, ns_strings)?;
    at("file", f.file, ns_strings)?;
    for (i, e) in f.endpoints.iter().enumerate() {
        at(&format!("endpoint {i} kind"), e.kind, ns_strings)?;
        at(&format!("endpoint {i} contract"), e.contract, ns_strings)?;
    }
    for (i, node) in f.nodes.iter().enumerate() {
        if matches!(node.kind(), NodeKind::NodeArg | NodeKind::NodeResult) {
            at(&format!("node {i} site"), node.site, ns)?;
        }
        at(
            &format!("node {i} type"),
            node.r#type,
            remap.types.len() as u32,
        )?;
        at(
            &format!("node {i} constant"),
            node.const_text,
            remap.consts.len() as u32,
        )?;
    }
    let content = |what: &str, c: &proto::Content| -> Result<(), LoadError> {
        match c.c.as_ref() {
            Some(C::Field(i)) => at(what, *i, remap.fields.len() as u32),
            Some(C::MapValueAt(i)) => at(what, *i, remap.consts.len() as u32),
            _ => Ok(()),
        }
    };
    let message = |what: &str, m: &proto::MessagePart| -> Result<(), LoadError> {
        for c in &m.path {
            content(what, c)?;
        }
        let texts = [m.place, m.contract];
        let mut texts = texts.iter().chain(&m.names);
        texts.try_for_each(|&i| at(what, i, ns_strings))
    };
    for (i, s) in f.sites.iter().enumerate() {
        let what = format!("site {i} part of a message");
        for m in &s.request {
            at(&what, m.param, s.args.len() as u32)?;
        }
        // a result that the code does not use has no node, so an answer can have none
        for m in s.request.iter().chain(&s.response) {
            message(&what, m)?;
        }
    }
    // A closed part names a parameter the endpoint enters, and its path is
    // a path of contents.
    for (i, e) in f.endpoints.iter().enumerate() {
        for (j, cp) in e.closed.iter().enumerate() {
            if !e.params.contains(&cp.param) {
                return err(format!(
                    "{file}: function {}: endpoint {i} closed {j} names parameter {}, \
                     which the endpoint does not enter",
                    f.iid, cp.param
                ));
            }
            for (k, c) in cp.path.iter().enumerate() {
                content(&format!("endpoint {i} closed {j} path {k}"), c)?;
            }
        }
        for m in e.requests.iter().chain(&e.answer) {
            message(&format!("endpoint {i} messages"), m)?;
        }
    }
    for (i, s) in f.steps.iter().enumerate() {
        at(&format!("step {i} from"), s.from, n)?;
        at(&format!("step {i} to"), s.to, n)?;
        if s.op() == Op::Store && s.clear.is_some() {
            return err(format!(
                "{file}: function {}: step {i} is a store with a clear; \
                 a frontend writes a new version of the cell with a copy",
                f.iid
            ));
        }
        if matches!(s.op(), Op::Load | Op::Store) {
            match &s.content {
                Some(c) => content(&format!("step {i} content"), c)?,
                None => {
                    return err(format!(
                        "{file}: function {}: step {i} has no content",
                        f.iid
                    ))
                }
            }
        }
        if let Some(c) = &s.clear {
            content(&format!("step {i} clear"), c)?;
        }
        if s.part > 0 {
            at(
                &format!("step {i} prefix"),
                s.prefix,
                remap.consts.len() as u32,
            )?;
        }
        if let Some(g) = &s.guard {
            if g.test == 0 {
                at(&format!("step {i} guard site"), g.site, ns)?;
            } else {
                at(
                    &format!("step {i} guard test"),
                    g.test - 1,
                    f.tests.len() as u32,
                )?;
            }
        }
    }
    for (i, s) in f.same.iter().enumerate() {
        at(&format!("same {i} a"), s.a, n)?;
        at(&format!("same {i} b"), s.b, n)?;
    }
    // The constant tests that guards refer to: every node reference is a
    // node of the function, and the constants are CONST nodes — a test
    // against a value that is not a constant can never decide membership.
    // An origin test (ORIGIN_IN, SAME_ORIGIN) reads too: under the passing
    // outcome its guarded copy is a read of `subject` whose URL start is
    // fixed. Only SAME_ORIGIN may carry empty consts (its comparison
    // target is the page's own origin) and MAP_KEYS (the keys are the keys
    // the map holds, and the map may hold none).
    for (i, t) in f.tests.iter().enumerate() {
        at(&format!("test {i} result"), t.result, n)?;
        at(&format!("test {i} value"), t.value, n)?;
        if t.subject != 0 {
            at(&format!("test {i} subject"), t.subject, n)?;
        }
        let kind = match proto::ConstTestKind::try_from(t.kind) {
            Ok(k) => k,
            _ => {
                return err(format!(
                    "{file}: function {}: test {i} has an unknown test kind {}",
                    f.iid, t.kind
                ))
            }
        };
        // A MAP_KEYS test of a map membership may also carry no constants:
        // the keys are the keys the map holds, and the map may hold none.
        if t.consts.is_empty()
            && kind != proto::ConstTestKind::ConstTestSameOrigin
            && kind != proto::ConstTestKind::ConstTestMapKeys
        {
            return err(format!(
                "{file}: function {}: test {i} has no constants",
                f.iid
            ));
        }
        for (k, c) in t.consts.iter().enumerate() {
            at(&format!("test {i} const {k}"), *c, n)?;
            if f.nodes
                .get(*c as usize)
                .is_none_or(|nd| nd.kind() != proto::NodeKind::NodeConst)
            {
                return err(format!(
                    "{file}: function {}: test {i} const {k} refers to node {c}, which is not a CONST node",
                    f.iid
                ));
            }
        }
    }
    for (i, s) in f.sites.iter().enumerate() {
        at(&format!("site {i} callee"), s.callee, ns_strings)?;
        at(&format!("site {i} method"), s.rpc, ns_strings)?;
        at(&format!("site {i} host"), s.host, ns_strings)?;
        for t in &s.targets {
            at(&format!("site {i} target"), *t, remap.callees.len() as u32)?;
            if *t == 0 {
                return err(format!(
                    "{file}: function {}: site {i} has target 0, which stands for no callee",
                    f.iid
                ));
            }
        }
        for a in &s.args {
            at(&format!("site {i} argument"), *a, n)?;
        }
        for r in &s.results {
            at(&format!("site {i} result"), *r, n)?;
        }
        if s.dispatch() == Dispatch::FuncValue {
            at(&format!("site {i} function value"), s.func_value, n)?;
        }
        for l in &s.lists {
            at(
                &format!("site {i} list argument"),
                l.arg,
                s.args.len() as u32,
            )?;
            for v in &l.values {
                at(&format!("site {i} list value"), *v, n)?;
            }
        }
    }
    // 0 stands for no block
    let blocks = f.blocks.len() as u32 + 1;
    for (i, s) in f.steps.iter().enumerate() {
        at(&format!("step {i} block"), s.from_block, blocks)?;
    }
    for (i, b) in f.blocks.iter().enumerate() {
        for j in &b.joined {
            at(&format!("block {i} joined value"), j.value, n)?;
            at(&format!("block {i} joined value"), j.from, blocks)?;
        }
        for e in &b.endings {
            at(&format!("block {i} ending"), e.from, blocks)?;
        }
        let only = b
            .endings
            .iter()
            .flat_map(|e| &e.only_when)
            .chain(b.joined.iter().flat_map(|j| &j.only_when));
        for c in b.checks.iter().chain(only) {
            if c.joined || c.outcome() == Outcome::Unspecified {
                at(&format!("block {i} checked value"), c.value, n)?;
            } else {
                at(
                    &format!("block {i} checked call"),
                    c.site,
                    f.sites.len() as u32,
                )?;
            }
        }
    }
    Ok(())
}

fn remap_content(c: &mut proto::Content, remap: &Remap) {
    match c.c.as_mut() {
        Some(C::Field(i)) => *i = remap.fields[*i as usize],
        Some(C::MapValueAt(i)) => *i = remap.consts[*i as usize],
        _ => {}
    }
}

/// One call site, resolved to candidates. A target that a package has a
/// record of is a function of the program; any other target is known by its
/// symbol only and gets the callee policy (catalog row by name, then the
/// typed default). A closed site states every target the call can reach:
/// with no target it reaches no function, and there is no extern fallback —
/// no candidate, no flow, no default.
fn candidates(
    prog: &mut Program,
    by_iid: &BTreeMap<String, u32>,
    dispatch: Dispatch,
    site: &RawSite,
) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for t in &site.targets {
        let callee = match by_iid.get(&t.iid) {
            Some(&g) if !t.iid.is_empty() => Callee::Func(g),
            _ if !site.contract.is_empty() => {
                prog.extern_callee(&contract::call_name(&t.symbol, &site.contract))
            }
            _ => prog.extern_callee(&t.symbol),
        };
        let recv_type = if dispatch == Dispatch::Interface {
            t.receiver_type
        } else {
            0
        };
        if !out
            .iter()
            .any(|c| c.callee == callee && c.recv_type == recv_type)
        {
            out.push(Candidate { callee, recv_type });
        }
    }
    if out.is_empty() && !site.closed && !site.callee.is_empty() {
        out.push(Candidate {
            callee: prog.extern_callee(&site.callee),
            recv_type: 0,
        });
    }
    out
}

/// Load the Flow IR files of one directory as one repository; the repo id
/// comes from the directory (see `repo_id_of`).
pub fn load(flow_dir: &Path) -> Result<Program, LoadError> {
    let repo = repo_id_of(flow_dir)?;
    load_repos(&[(repo, flow_dir.to_path_buf())])
}

/// Load the Flow IR of several repositories into one program. One input is
/// one repo. A repo that repeats an input dir exactly is loaded once; two
/// different dirs that claim the same repo id are an error.
///
/// How the loader keeps the repos apart: inside the program a function's
/// iid is the repo id, U+0001, and the iid the frontend wrote. A FuncRef
/// node names its target the same way, and a Callee record of a package
/// names its target the same way. So two repos that use the same iid or
/// the same symbol stay two functions: a call in repo A resolves only to
/// records that came from repo A, and a function of repo A never gets
/// repo B's body. Inside one repo, functions of several packages that
/// share an iid still dedup to one, as with one dir.
pub fn load_repos(inputs: &[(String, PathBuf)]) -> Result<Program, LoadError> {
    let mut dirs: BTreeMap<&str, &Path> = BTreeMap::new();
    for (id, dir) in inputs {
        match dirs.get(id.as_str()) {
            None => {
                dirs.insert(id.as_str(), dir.as_path());
            }
            Some(prev) if *prev == dir.as_path() => {}
            Some(prev) => {
                return err(format!(
                    "two --flow-ir dirs claim the repo id {id}: {} and {}",
                    prev.display(),
                    dir.display()
                ))
            }
        }
    }
    let mut prog = Program::new();
    /// A function as one package states it, with the names resolved: the
    /// tables of two packages differ, so two copies of one function are
    /// compared by what the indexes name.
    struct Pending {
        func: Func,
        raw_sites: Vec<RawSite>,
    }
    let mut pending: Vec<Pending> = Vec::new();
    for (repo_name, flow_dir) in &dirs {
        let repo = prog.repo_id(repo_name);
        let names = files_of(flow_dir)?;
        if names.is_empty() {
            return err(format!("{}: no Flow IR files", flow_dir.display()));
        }
        for name in &names {
            let mut pkg: FlowPackage = read(&flow_dir.join(name))?;
            if check_manifest(&pkg, name)? {
                prog.packages_without_decl_types += 1;
            }
            if pkg.strings.first().is_some_and(|s| !s.is_empty()) {
                return err(format!("{name}: string 0 must be the empty string"));
            }
            if pkg.callees.is_empty()
                && pkg
                    .functions
                    .iter()
                    .any(|f| f.sites.iter().any(|s| !s.targets.is_empty()))
            {
                return err(format!(
                    "{name}: a site has targets, but the package has no callee table"
                ));
            }
            let types: Vec<u32> = pkg
                .types
                .iter()
                .map(|t| prog.type_id(norm_type(t)))
                .collect();
            let strings = if pkg.strings.is_empty() {
                vec![String::new()]
            } else {
                pkg.strings.clone()
            };
            let remap = Remap {
                fields: pkg
                    .fields
                    .iter()
                    .map(|f| {
                        let owner = pkg
                            .types
                            .get(f.owner_type as usize)
                            .map(|t| norm_type(t).to_string())
                            .unwrap_or_default();
                        let i = prog.field_def(&owner, &f.name, &f.wire).payload();
                        prog.fields[i as usize].loops |= f.loops;
                        i
                    })
                    .collect(),
                consts: pkg.consts.iter().map(|c| prog.constant(c)).collect(),
                callees: Vec::new(),
                strings,
                types,
            };
            if remap.types.first() != Some(&0) && !pkg.types.is_empty() {
                return err(format!("{name}: type 0 must be the empty string"));
            }
            let stated = pkg.manifest.as_ref().and_then(|m| m.language.clone());
            let stated = stated.unwrap_or_default();
            let language = Language {
                free_arguments: stated.free_arguments,
                types_by_shape: stated.types_by_shape,
                named_interface_is_object: stated.named_interface_is_object,
            };
            // FACT_TEXT_FREE_TYPES is optional: when a manifest states it, the
            // package's `text_free_types` name the types whose values can hold
            // no text. The indices are into the package's type table; the
            // remap puts them into the program's table. A manifest without the
            // fact states nothing: no type is text-free.
            if pkg
                .manifest
                .as_ref()
                .is_some_and(|m| m.facts.contains(&(FactKind::FactTextFreeTypes as i32)))
            {
                prog.has_text_free_types = true;
                for (i, &t) in pkg.text_free_types.iter().enumerate() {
                    let Some(&tt) = remap.types.get(t as usize) else {
                        return err(format!(
                            "{name}: text_free_types {i} refers to type {t}, \
                             but there are {} types",
                            remap.types.len()
                        ));
                    };
                    if tt == 0 {
                        return err(format!("{name}: text_free_types {i} names the empty type"));
                    }
                    prog.text_free_types.insert(tt);
                }
            }
            let mut remap = remap;
            for (i, c) in pkg.callees.iter().enumerate() {
                let Some(symbol) = remap.strings.get(c.symbol as usize) else {
                    return err(format!(
                        "{name}: callee {i} symbol refers to {}, but there are {} strings",
                        c.symbol,
                        remap.strings.len()
                    ));
                };
                let Some(&receiver_type) = remap.types.get(c.receiver_type as usize) else {
                    return err(format!(
                        "{name}: callee {i} receiver type refers to {}, but there are {} types",
                        c.receiver_type,
                        remap.types.len()
                    ));
                };
                if i > 0 && symbol.is_empty() {
                    return err(format!("{name}: callee {i} has no symbol"));
                }
                if receiver_type != 0 {
                    prog.set_receiver_type(symbol, receiver_type);
                }
                remap.callees.push(CalleeEntry {
                    // the iid inside the program names the repo too (see
                    // `load_repos`); an empty iid stays empty: it means no
                    // package has a record of the callee
                    iid: if c.iid.is_empty() {
                        String::new()
                    } else {
                        format!("{repo_name}\u{1}{}", c.iid)
                    },
                    symbol: symbol.clone(),
                    receiver_type,
                });
            }
            for im in &pkg.iface_methods {
                let Some(&t) = remap.types.get(im.r#type as usize) else {
                    return err(format!(
                        "{name}: iface_methods refers to a type that does not exist"
                    ));
                };
                let names = im
                    .methods
                    .iter()
                    .filter_map(|m| remap.strings.get(*m as usize));
                let names = names
                    .filter_map(|m| m.split('(').next())
                    .map(str::to_string);
                prog.iface_methods.entry(t).or_default().extend(names);
            }
            for (i, im) in pkg.implements.iter().enumerate() {
                let (Some(&t), Some(iface)) = (
                    remap.types.get(im.r#type as usize),
                    remap.strings.get(im.iface as usize),
                ) else {
                    return err(format!(
                        "{name}: implements {i} refers to a table entry that does not exist"
                    ));
                };
                if t == 0 || iface.is_empty() {
                    return err(format!(
                        "{name}: implements {i} names no type or no interface"
                    ));
                }
                prog.add_implements(t, iface);
            }
            for mut ff in std::mem::take(&mut pkg.functions) {
                check_function(&ff, name, &remap)?;
                // A guard on a step that is not a copy would silently do
                // nothing: the engine reads guards on copies only. Count the
                // stray guards and keep the first sites; a package with any
                // gets one stderr line. This is not a load error: the run
                // stays sound, the guard just clears nothing.
                let guards_before = prog.guards_on_non_copy;
                for (si, s) in ff.steps.iter().enumerate() {
                    if s.guard.is_some() && s.op() != Op::Copy {
                        prog.guards_on_non_copy += 1;
                        if prog.guards_on_non_copy_sites.len() < 20 {
                            prog.guards_on_non_copy_sites.push((
                                format!("{name}:{}", remap.strings[ff.symbol as usize]),
                                si as u32,
                            ));
                        }
                    }
                }
                if prog.guards_on_non_copy > guards_before {
                    eprintln!(
                        "load: {}: {} guard(s) on steps that are not copies; \
                         the engine reads guards on copies only",
                        name,
                        prog.guards_on_non_copy - guards_before
                    );
                }
                for node in ff.nodes.iter_mut() {
                    node.r#type = remap.types[node.r#type as usize];
                    node.const_text = remap.consts[node.const_text as usize];
                    // a FuncRef names its target the way the program spells
                    // iids: repo id, U+0001, the iid the frontend wrote
                    if node.kind() == NodeKind::NodeFuncRef && !node.func.is_empty() {
                        node.func = format!("{repo_name}\u{1}{}", node.func);
                    }
                }
                for s in ff.steps.iter_mut() {
                    if let Some(c) = s.content.as_mut() {
                        remap_content(c, &remap);
                    }
                    // decl_types index the package's type table, like the node
                    // types: a run of several packages reads them in the
                    // program's table.
                    for dt in s.decl_types.iter_mut() {
                        let Some(&t) = remap.types.get(*dt as usize) else {
                            return err(format!(
                                "{name}: function {}: a step's decl_types refers to type {dt}, \
                                 which is outside the package's type table",
                                ff.iid
                            ));
                        };
                        *dt = t;
                    }
                    if let Some(c) = s.clear.as_mut() {
                        remap_content(c, &remap);
                    }
                    // `prefix` indexes the package's const table, like the
                    // content constants: a run of several packages reads it in
                    // the program's table. It is read only when `part` is set.
                    if s.part > 0 {
                        s.prefix = remap.consts[s.prefix as usize];
                    }
                }
                for n in ff.nodes.iter() {
                    if n.kind() == NodeKind::NodeGlobal {
                        prog.symbol(&n.symbol);
                    }
                }
                // FACT_CLOSED_SOURCES is optional: a manifest without it states
                // no closed parts, not "no part is closed".
                let states_closed_sources = pkg
                    .manifest
                    .as_ref()
                    .is_some_and(|m| m.facts.contains(&(FactKind::FactClosedSources as i32)));
                let symbol = remap.strings[ff.symbol as usize].clone();
                if symbol.is_empty() {
                    return err(format!("{name}: function {} has no symbol", ff.iid));
                }
                let file = remap.strings[ff.file as usize].clone();
                // FACT_REQUESTS is optional: a manifest without it does not state where the parts of a request are
                let states_requests = pkg
                    .manifest
                    .as_ref()
                    .is_some_and(|m| m.facts.contains(&(FactKind::FactRequests as i32)));
                let part = |param: u32, path: &[proto::Content]| ParamPart {
                    param,
                    placed: false,
                    in_result: false,
                    path: path
                        .iter()
                        .cloned()
                        .map(|mut c| {
                            remap_content(&mut c, &remap);
                            content_of(&c)
                        })
                        .collect(),
                };
                let closed_parts = |e: &proto::Endpoint| match states_closed_sources {
                    true => e.closed.iter().map(|c| part(c.param, &c.path)).collect(),
                    false => Vec::new(),
                };
                let endpoints = ff
                    .endpoints
                    .iter()
                    .map(|e| EndpointInfo {
                        kind: remap.strings[e.kind as usize].clone(),
                        contract: remap.strings[e.contract as usize].clone(),
                        params: e.params.clone(),
                        closed: closed_parts(e),
                        requests: e
                            .requests
                            .iter()
                            .map(|m| ParamPart {
                                placed: states_requests && m.place != 0,
                                ..part(m.param, &m.path)
                            })
                            .collect(),
                        answer: e.answer.as_ref().map(|m| ParamPart {
                            placed: states_requests && m.place != 0,
                            in_result: states_requests && m.result,
                            ..part(m.param, &m.path)
                        }),
                    })
                    .collect();
                // FACT_CLOSED_DISPATCH is optional: a manifest without it states
                // no closed site, not "no site is closed".
                let states_closed_dispatch = pkg
                    .manifest
                    .as_ref()
                    .is_some_and(|m| m.facts.contains(&(FactKind::FactClosedDispatch as i32)));
                // FACT_REMOTE_SITES is optional: a manifest without it states
                // no remote site, not "no site is remote".
                let states_remote = pkg
                    .manifest
                    .as_ref()
                    .is_some_and(|m| m.facts.contains(&(FactKind::FactRemoteSites as i32)));
                // FACT_ORDER is optional too
                let ordered = pkg
                    .manifest
                    .as_ref()
                    .is_some_and(|m| m.facts.contains(&(FactKind::FactOrder as i32)));
                let raw_sites: Vec<RawSite> = ff
                    .sites
                    .iter()
                    .map(|s| RawSite {
                        callee: callee_name(s, &remap.strings),
                        targets: s
                            .targets
                            .iter()
                            .map(|t| remap.callees[*t as usize].clone())
                            .collect(),
                        // nothing else runs in a call that the steps state
                        closed: states_closed_dispatch && s.closed || s.stated,
                        stated: s.stated,
                        remote: states_remote && s.remote,
                        like: (s.like != 0).then(|| remap.strings[s.like as usize].clone()),
                        contract: match contract::kind(&remap.strings[s.rpc as usize]) {
                            Some(_) => contract::with_host(
                                &remap.strings[s.rpc as usize],
                                &remap.strings[s.host as usize],
                            ),
                            None => String::new(),
                        },
                    })
                    .collect();
                // the indexes of the package tables mean nothing outside it
                ff.symbol = 0;
                ff.file = 0;
                for e in ff.endpoints.iter_mut() {
                    e.kind = 0;
                    e.contract = 0;
                    e.closed.clear();
                    e.requests.clear();
                    e.answer = None;
                }
                for s in ff.sites.iter_mut() {
                    s.callee = 0;
                    s.targets.clear();
                    s.remote = false;
                    s.rpc = 0;
                    s.host = 0;
                    s.answer = 0;
                    s.sends = false;
                    s.like = 0;
                    s.request.clear();
                    s.response.clear();
                }
                let mut folders = stated.library_folders.iter();
                let func = Func {
                    language,
                    is_library: folders.any(|x| !x.is_empty() && symbol.starts_with(x.as_str())),
                    name: symbol,
                    file,
                    line: ff.line,
                    // the iid inside the program names the repo too (see
                    // `load_repos`)
                    iid: format!("{repo_name}\u{1}{}", ff.iid),
                    repo,
                    endpoints,
                    flow: ff,
                    variables: Default::default(),
                    ordered,
                    ndecl: 0,
                    ncap: 0,
                    sites: Vec::new(),
                };
                pending.push(Pending { func, raw_sites });
            }
        }
    }
    // register functions, then resolve call targets
    let mut by_iid: BTreeMap<String, u32> = BTreeMap::new();
    // A frontend may write one function twice (a wrapper that two packages
    // both reach). Equal copies are one function; different ones are an error.
    let mut kept: Vec<Pending> = Vec::new();
    for p in pending {
        match by_iid.get(&p.func.iid) {
            None => {
                by_iid.insert(p.func.iid.clone(), kept.len() as u32);
                kept.push(p);
            }
            Some(&i) => {
                let k = &kept[i as usize];
                let same = k.func.flow == p.func.flow
                    && k.func.name == p.func.name
                    && k.func.file == p.func.file
                    && k.func.endpoints == p.func.endpoints
                    && k.raw_sites == p.raw_sites;
                if !same {
                    return err(format!(
                        "two different Flow IR functions have iid {}",
                        p.func.iid
                    ));
                }
                prog.duplicate_functions += 1;
            }
        }
    }
    let mut funcs = Vec::with_capacity(kept.len());
    for p in kept {
        let mut func = p.func;
        for (site, raw) in func.flow.sites.iter().zip(&p.raw_sites) {
            let cands = if site.dispatch() == Dispatch::FuncValue {
                Vec::new()
            } else {
                candidates(&mut prog, &by_iid, site.dispatch(), raw)
            };
            let interface_method = (site.dispatch() == Dispatch::Interface
                && !raw.callee.is_empty())
            .then(|| raw.callee.clone());
            func.sites.push(SiteInfo {
                candidates: cands,
                interface_method,
                closed: raw.closed,
                row_only: false,
                unreachable: false,
                stated: raw.stated,
                remote: raw.remote,
                renders: Vec::new(),
                like: raw.like.clone(),
                value_name: (site.dispatch() == Dispatch::FuncValue && !raw.callee.is_empty())
                    .then(|| raw.callee.clone()),
            });
        }
        funcs.push(func);
    }
    let arity = derive_arity(&funcs);
    for (f, (ndecl, ncap)) in funcs.iter_mut().zip(arity) {
        f.ndecl = ndecl;
        f.ncap = ncap;
    }
    prog.funcs = funcs;
    crate::one_body::join_fields(&mut prog);
    prog.seal();
    // a function whose body is not analysed gets no summary
    for f in &prog.funcs {
        if f.flow.body() == BodyState::BodyUnspecified {
            return err(format!("function {}: body state is not set", f.name));
        }
    }
    Ok(prog)
}

/// The number of declared parameters and of captured variables of each
/// function, from the Flow IR alone. A captured variable is stored into the
/// closure under `Capture(k)` where the closure is made; the declared
/// parameters are those before the captured ones.
pub fn derive_arity(funcs: &[Func]) -> Vec<(u32, u32)> {
    let by_iid: BTreeMap<&str, usize> = funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.iid.as_str(), i))
        .collect();
    let mut ncap = vec![0u32; funcs.len()];
    for f in funcs {
        let n = f.flow.nodes.len();
        let mut rep: Vec<usize> = (0..n).collect();
        fn find(rep: &mut [usize], x: usize) -> usize {
            let mut r = x;
            while rep[r] != r {
                r = rep[r];
            }
            let mut c = x;
            while rep[c] != r {
                let next = rep[c];
                rep[c] = r;
                c = next;
            }
            r
        }
        for s in &f.flow.same {
            let (a, b) = (find(&mut rep, s.a as usize), find(&mut rep, s.b as usize));
            rep[a] = b;
        }
        for (i, node) in f.flow.nodes.iter().enumerate() {
            if node.kind() != NodeKind::NodeFuncRef {
                continue;
            }
            let Some(&g) = by_iid.get(node.func.as_str()) else {
                continue;
            };
            let class = find(&mut rep, i);
            for st in &f.flow.steps {
                if st.op() != Op::Store {
                    continue;
                }
                if let Some(C::Capture(k)) = st.content.as_ref().and_then(|c| c.c.as_ref()) {
                    if find(&mut rep, st.to as usize) == class {
                        ncap[g] = ncap[g].max(*k + 1);
                    }
                }
            }
        }
    }
    funcs
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let maxp = f
                .flow
                .nodes
                .iter()
                .filter(|n| n.kind() == NodeKind::NodeParam)
                .map(|n| n.index + 1)
                .max()
                .unwrap_or(0);
            (maxp.saturating_sub(ncap[i]), ncap[i])
        })
        .collect()
}
