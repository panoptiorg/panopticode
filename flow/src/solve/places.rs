//! Function values in places that several functions share: a package
//! variable, or a field of an object that the outside gives (the receiver
//! of a request handler). No call chain leads from the store of such a
//! value to its call, so the place is the link.
//!
//! The first pass solves all functions. Each solve tells what the function
//! puts into places and which places its calls read (`Found`). The next
//! passes answer these questions from the table of all places, give the
//! functions to the calls, and solve again: the functions whose answers
//! changed, and the callers of a function whose summary changed.

use super::local::last_field;
use super::signatures::{open_call, Call};
use super::*;

/// The most passes in a program with functions of such a language, see
/// `Limits::place_passes`.
const PASSES_WITH_FREE_ARGUMENTS: usize = 3;

/// The functions that one place can give. A place that holds one value at
/// a time and gets more functions than this says nothing about one of them.
const PLACE_FUNCTIONS: usize = 16;
/// The functions that a list or a map can give: all of them are in it.
pub(super) const TABLE_FUNCTIONS: usize = 256;
/// The functions that a start can hold (`start_lists`). Only the start calls
/// them, each one once.
const START_FUNCTIONS: usize = 4096;
/// A list or a map with more functions than this is a table of handlers. A
/// caller does not know which handler runs: what the handlers call is
/// answered where the table is read.
pub(super) const BIG_TABLE: usize = 32;
/// The functions that can call the values of one place, when their callers say
/// which function runs.
const CARRIED_CALLS: usize = 64;
/// The places that one question can go through.
const PLACE_LINKS: usize = 256;

/// A place that can hold a function value.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Place {
    /// A package variable, and the path below it.
    Global(u32, Path),
    /// An object, and the path below it. The path starts at a field, so it
    /// names the type of the object.
    Object(Path),
}

impl Place {
    /// The place below an object: the path from its first field on.
    pub(super) fn object(path: Path) -> Option<Place> {
        let i = path
            .items()
            .iter()
            .position(|c| c.kind() == ContentKind::Field)?;
        Some(Place::Object(path.suffix(i)))
    }

    /// The objects on the path to this place, the outer one first.
    pub(super) fn objects(self) -> impl Iterator<Item = Place> {
        let path = self.path();
        let at = move |i: &usize| path.item(*i).kind() == ContentKind::Field;
        (0..path.len())
            .filter(at)
            .map(move |i| Place::Object(path.suffix(i)))
    }

    /// The lists and the maps on the path to this place, with the last one
    /// when the place is a value of it.
    fn tables(self) -> impl Iterator<Item = Place> {
        let path = self.path();
        let in_table =
            |c: Content| matches!(c.kind(), ContentKind::Element | ContentKind::MapValue);
        let ends = (1..=path.len()).filter(move |i| in_table(path.item(*i - 1)));
        ends.map(move |i| Path::of(&path.items()[..i]))
            .filter_map(Place::object)
    }

    pub(super) fn path(self) -> Path {
        match self {
            Place::Global(_, p) | Place::Object(p) => p,
        }
    }

    pub(super) fn below(self, tail: Path) -> Option<Place> {
        let (path, cut) = self.path().concat(tail);
        (!cut && !path.rest()).then_some(match self {
            Place::Global(s, _) => Place::Global(s, path),
            Place::Object(_) => Place::Object(path),
        })
    }
}

/// What a place gets.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Held {
    Func(u32),
    /// What another place holds.
    Of(Place),
}

/// The flag is `true` when a flow without a guess brings the value.
pub(super) type Puts = BTreeMap<Place, BTreeMap<Held, bool>>;

/// What different objects hold at one place. A part of another content is
/// left out: an object that gets its functions one after the other has
/// several versions.
type Contents = BTreeSet<BTreeSet<Held>>;

pub(super) fn add_content(all: &mut Contents, new: &BTreeSet<Held>) {
    if !all.iter().any(|c| new.is_subset(c)) {
        all.retain(|c| !c.is_subset(new));
        all.insert(new.clone());
    }
}

/// What the last solve of a function found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub(super) puts: Puts,
    /// What the function puts from its own parameters. It counts when no
    /// caller of the program gives these objects.
    pub(super) given: Puts,
    /// What the objects of the function hold at the places of `puts`.
    pub(super) contents: BTreeMap<Place, Contents>,
    /// The fields that get a value from a parameter, in an object that no
    /// caller sees: the table does not know what they hold.
    pub(super) kept: BTreeSet<Content>,
    /// The fields and the variables that also get a function without a body.
    pub(super) outside: BTreeSet<Place>,
    pub(super) wants: Vec<Want>,
    /// The parameters that the function calls: the port and the path to the
    /// value.
    pub(super) open: BTreeSet<(Base, Path)>,
    pub(super) calls: Vec<ValueCall>,
    /// The functions with a body that it calls.
    pub(super) callees: BTreeSet<u32>,
}

impl Found {
    pub(super) fn put(puts: &mut Puts, place: Place, held: Held, sure: bool) {
        if held != Held::Of(place) {
            *puts.entry(place).or_default().entry(held).or_default() |= sure;
        }
    }
}

/// A call that needs the function value at `path` below `at`, and the
/// places that the value comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// A node of the function, a parameter or the receiver.
    pub at: Port,
    pub path: Path,
    pub from: BTreeSet<Place>,
    /// The signature of the call.
    pub(super) call: Call,
    /// A rule names the place: a field with this name in another object says
    /// nothing about this one.
    pub(super) of_rule: bool,
}

/// A call of a function value, as a solve of its function left it.
#[derive(Clone, Debug, Default)]
pub struct ValueCall {
    pub site: u32,
    /// The functions of the program that reach the value.
    pub funcs: usize,
    /// The value is a part of what a caller gives.
    pub open: bool,
    /// The value comes from a package variable.
    pub global: bool,
    /// The value is a part of an object that a call without a body gives.
    pub unknown: bool,
}

/// A function value that a place gives to a function at its start.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct PlaceSeed {
    pub at: Port,
    pub path: Path,
    pub func: u32,
    pub sure: bool,
    pub place: Place,
}

/// The state of the passes in the solver.
#[derive(Default)]
pub(super) struct Places {
    pub found: Vec<Found>,
    /// Did a solve write the entry of `found`?
    pub told: Vec<bool>,
    /// The function values that each function starts with.
    pub seeds: Vec<Vec<PlaceSeed>>,
    /// The places below an unknown object that a function asked for. The
    /// answer does not take the question back.
    pub asked: Vec<BTreeSet<(u32, Path)>>,
    /// The places that do not tell which function a call gets: the objects
    /// of the program hold different functions there, or a function that
    /// only the callers know. The call goes up to the callers, and the path
    /// from their objects is longer: it can tell more.
    pub carried: BTreeSet<Place>,
}

/// All places of the program.
#[derive(Default)]
struct Table {
    globals: BTreeMap<u32, BTreeMap<Path, BTreeMap<Held, bool>>>,
    /// By the first field.
    objects: BTreeMap<Content, BTreeMap<Path, BTreeMap<Held, bool>>>,
    contents: BTreeMap<Content, BTreeMap<Path, Contents>>,
    outside: BTreeSet<Place>,
    /// See `Found::kept`.
    kept: BTreeSet<Content>,
}

#[derive(Clone, Default)]
struct Answer {
    funcs: Vec<(u32, bool)>,
    /// How the table answered, for the statistics.
    kind: &'static str,
}

impl Table {
    fn add(&mut self, puts: &Puts) {
        for (place, held) in puts {
            let to = match place {
                Place::Global(s, p) => self.globals.entry(*s).or_default().entry(*p),
                Place::Object(p) => self.objects.entry(p.item(0)).or_default().entry(*p),
            }
            .or_default();
            for (h, sure) in held {
                *to.entry(*h).or_default() |= sure;
            }
        }
    }

    /// The functions at a place, and what the places hold that it gets its
    /// value from. The flag of a function says that one way to it has no
    /// guess. The second value says that the search went through all places.
    fn functions(&self, place: Place, fits: &impl Fn(u32) -> bool) -> (BTreeMap<u32, bool>, bool) {
        let mut out = BTreeMap::new();
        let mut complete = true;
        for only_sure in [true, false] {
            let mut seen = BTreeSet::from([place]);
            let mut work = vec![place];
            while let Some(at) = work.pop() {
                let (path, entries) = match at {
                    Place::Global(s, p) => (p, self.globals.get(&s)),
                    Place::Object(p) => (p, self.objects.get(&p.item(0))),
                };
                for (p, held) in entries.into_iter().flatten() {
                    let Some(exact) = leads_to(*p, path) else {
                        continue;
                    };
                    let below = path.suffix(p.len());
                    for (h, sure) in held
                        .iter()
                        .filter(|(_, sure)| !only_sure || (exact && **sure))
                    {
                        match h {
                            Held::Func(g) if below.is_itself() && fits(*g) => {
                                *out.entry(*g).or_default() |= only_sure && exact && *sure;
                            }
                            Held::Of(q) => {
                                let Some(q) = q.below(below).filter(|q| !seen.contains(q)) else {
                                    continue;
                                };
                                if seen.len() < PLACE_LINKS {
                                    seen.insert(q);
                                    work.push(q);
                                } else {
                                    complete = false;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        (out, complete)
    }

    /// Do the objects of the program hold different functions at the place?
    /// Nothing is known of it: the same question for the inner objects.
    fn differs(&self, place: Place, fits: &impl Fn(u32) -> bool) -> bool {
        let Place::Object(whole) = place else {
            return false;
        };
        if last_field(&whole).is_some_and(|f| self.kept.contains(&f)) {
            return true;
        }
        for at in place.objects() {
            let path = at.path();
            let mut all = Contents::new();
            for (p, contents) in self.contents.get(&path.item(0)).into_iter().flatten() {
                if leads_to(*p, path).is_none() {
                    continue;
                }
                let below = path.suffix(p.len());
                for c in contents {
                    let mut funcs = BTreeSet::new();
                    for h in c {
                        match h {
                            Held::Func(g) if below.is_itself() && fits(*g) => {
                                funcs.insert(*h);
                            }
                            Held::Of(q) => {
                                let found = q
                                    .below(below)
                                    .map(|q| self.functions(q, fits).0)
                                    .unwrap_or_default();
                                funcs.extend(found.into_keys().map(Held::Func));
                            }
                            _ => {}
                        }
                    }
                    add_content(&mut all, &funcs);
                }
            }
            all.remove(&BTreeSet::new());
            if !all.is_empty() {
                return all.len() > 1;
            }
        }
        false
    }

    /// The functions that a call gets when it reads the place. It is sure
    /// of a function when the whole way to the place is known and the place
    /// holds no other function, or is a list or a map, which holds them all.
    /// A search that did not go through all places is sure of nothing.
    fn answer(
        &self,
        place: Place,
        own: &impl Fn(Place) -> bool,
        fits: &impl Fn(u32) -> bool,
        of_start: bool,
        of_rule: bool,
    ) -> Answer {
        let many = place.path().items().iter().any(|c| {
            matches!(
                c.kind(),
                ContentKind::Element | ContentKind::MapValue | ContentKind::MapKey
            )
        });
        let (mut funcs, mut complete) = self.functions(place, fits);
        let whole = !funcs.is_empty();
        if !whole && !of_rule {
            // nothing is known of this object: the functions that the inner
            // objects have in other places
            let found = place
                .objects()
                .filter(|p| *p != place)
                .map(|p| self.functions(p, fits));
            for (f, all) in found {
                complete &= all;
                if !f.is_empty() {
                    funcs = f;
                    break;
                }
            }
        }
        let most = match many && whole {
            true if of_start => START_FUNCTIONS,
            true => TABLE_FUNCTIONS,
            false => PLACE_FUNCTIONS,
        };
        if funcs.is_empty() || funcs.len() > most {
            let kind = match (funcs.is_empty(), complete) {
                (false, _) => "too_many",
                (_, true) => "nothing",
                _ => "cut",
            };
            return Answer {
                funcs: Vec::new(),
                kind,
            };
        }
        let only = whole
            && complete
            && own(place)
            && !self.differs(place, fits)
            && (many || funcs.len() == 1);
        let kind = match (only, whole) {
            _ if !complete => "cut",
            (true, _) => "all",
            (_, true) => "one_of",
            _ => "other_object",
        };
        Answer {
            funcs: funcs
                .into_iter()
                .map(|(f, sure)| (f, sure && only))
                .collect(),
            kind,
        }
    }
}

/// Does what is stored under `stored` reach a read of `asked`? `Some(true)`:
/// each value of the place is at the place that the read asks for. An
/// unknown key can be the asked one, or another.
pub(super) fn leads_to(stored: Path, asked: Path) -> Option<bool> {
    let mut exact = true;
    if stored.len() > asked.len() {
        return None;
    }
    for (s, a) in stored.items().iter().zip(asked.items()) {
        if !s.matches(*a) {
            return None;
        }
        exact &= s == a || !matches!(a.kind(), ContentKind::MapValueAt | ContentKind::Field);
    }
    Some(exact)
}

/// The list of the functions that the start `f` holds at `path` below `at`.
fn start_list(prog: &Program, f: u32, at: Base, path: Path) -> Option<Place> {
    let list = prog.start_lists.variable(f, at)?;
    Place::Global(list, Path::of(&[Content::element()])).below(path)
}

/// The package of a qualified name: `path/pkg.Name`, `(*path/pkg.T).M`.
fn package_of(name: &str) -> &str {
    let n = name.trim_start_matches(['(', '*', '[', ']']);
    let n = &n[..n.find(['[', '(', ')', ' ', '{']).unwrap_or(n.len())];
    let from = n.rfind('/').map_or(0, |i| i + 1);
    n[from..].find('.').map_or(n, |i| &n[..from + i])
}

impl<'p, W: Weight> Solver<'p, W> {
    /// The passes after the first solve of all functions.
    pub(super) fn solve_places(&mut self, comps: &[Vec<u32>], comp_of: &[u32], calls: &[Vec<u32>]) {
        let prog = self.prog;
        let n = prog.funcs.len();
        let packages: BTreeSet<&str> = prog
            .funcs
            .iter()
            .filter(|f| f.has_body())
            .map(|f| package_of(&f.name))
            .collect();
        let own_fields: Vec<bool> = prog
            .fields
            .iter()
            .map(|x| {
                let owner = prog.types[x.owner as usize].as_str();
                // a type without a name belongs to the program: `struct{…}` in Go, `object` in TypeScript
                owner.is_empty()
                    || owner == "object"
                    || owner.starts_with("struct")
                    || packages.contains(package_of(owner))
            })
            .collect();
        let own_symbols: Vec<bool> = prog
            .symbols
            .iter()
            .map(|s| packages.contains(package_of(s)))
            .collect();
        // The order of the solves: a function is behind when a function that
        // it calls changed after its own last solve.
        let mut clock = 0usize;
        let mut solved = vec![0usize; n];
        let mut changed = vec![0usize; n];
        // Where one call can reach many functions, the places of a large
        // program do not settle in any number of passes, and each pass
        // solves most functions again.
        let free = prog.funcs.iter().any(|f| f.language.free_arguments);
        let last_pass = match free {
            true => self.limits.place_passes.min(PASSES_WITH_FREE_ARGUMENTS),
            false => self.limits.place_passes,
        };
        for pass in 0..=last_pass {
            let mut called = vec![false; n];
            for (f, x) in self.places.found.iter().enumerate() {
                let by_place: BTreeSet<u32> = self.places.seeds[f].iter().map(|s| s.func).collect();
                for g in x
                    .callees
                    .iter()
                    .filter(|g| comp_of[**g as usize] != comp_of[f] && !by_place.contains(g))
                {
                    called[*g as usize] = true;
                }
            }
            let entry = |f: usize| !called[f] || !prog.funcs[f].endpoints.is_empty();
            let mut table = Table::default();
            for (f, x) in self.places.found.iter().enumerate() {
                table.add(&x.puts);
                if entry(f) {
                    table.add(&x.given);
                }
                table.outside.extend(&x.outside);
                table.kept.extend(&x.kept);
                for (place, contents) in &x.contents {
                    if let Place::Object(p) = place {
                        let all = table
                            .contents
                            .entry(p.item(0))
                            .or_default()
                            .entry(*p)
                            .or_default();
                        contents.iter().for_each(|c| add_content(all, c));
                    }
                }
            }
            // The functions that only the program puts there: the type of
            // each object and the variable are its own.
            let own = |place: Place| {
                let variable = match place {
                    Place::Global(s, _) => own_symbols[s as usize],
                    Place::Object(_) => true,
                };
                let mut objects = place.objects();
                variable
                    && objects.all(|p| own_fields[p.path().item(0).payload() as usize])
                    && !place
                        .objects()
                        .chain([place])
                        .any(|p| table.outside.contains(&p))
            };
            let mut answers: BTreeMap<(Place, Call, bool), Answer> = BTreeMap::new();
            let mut fresh = vec![false; n];
            if self.limits.exact_callbacks {
                self.carry_more(&table, &mut fresh);
            }
            for (f, x) in self.places.found.iter().enumerate() {
                let mut seeds: Vec<PlaceSeed> = Vec::new();
                let given = x.open.iter().filter_map(|(b, path)| {
                    let at = match b {
                        Base::Receiver => Port::Receiver,
                        Base::Param(i) => Port::Param(*i),
                    };
                    let field = Place::object(*path);
                    let place = field.or_else(|| start_list(prog, f as u32, *b, *path))?;
                    let here = entry(f)
                        || (self.limits.exact_callbacks && !self.places.carried.contains(&place));
                    here.then(|| {
                        (
                            at,
                            *path,
                            place,
                            open_call(&self.open_signatures[f], (*b, *path)),
                            false,
                        )
                    })
                });
                let asked = x.wants.iter().flat_map(|w| {
                    w.from
                        .iter()
                        .map(|p| (w.at, w.path, *p, w.call.clone(), w.of_rule))
                });
                for (at, path, place, call, of_rule) in asked.chain(given) {
                    let of_start = matches!(place, Place::Global(s, _) if prog.start_lists.has(s));
                    let fits = |g: u32| {
                        self.setup.signatures.fits(g, &call)
                            && !(of_start && prog.start_lists.gets_no_more(g))
                    };
                    let answer = answers
                        .entry((place, call.clone(), of_rule))
                        .or_insert_with(|| table.answer(place, &own, &fits, of_start, of_rule));
                    for &(func, sure) in &answer.funcs {
                        match seeds
                            .iter_mut()
                            .find(|s| (s.at, s.path, s.func) == (at, path, func))
                        {
                            Some(s) => s.sure |= sure,
                            None => seeds.push(PlaceSeed {
                                at,
                                path,
                                func,
                                sure,
                                place,
                            }),
                        }
                    }
                }
                let old = &mut self.places.seeds[f];
                if seeds != *old {
                    fresh[f] = true;
                    if pass == last_pass {
                        // the places did not settle: no function is sure
                        old.retain(|o| {
                            !seeds
                                .iter()
                                .any(|s| (s.at, s.path, s.func) == (o.at, o.path, o.func))
                        });
                        seeds.append(old);
                        seeds.iter_mut().for_each(|s| s.sure = false);
                    }
                    *old = seeds;
                }
            }
            self.stats.place_answers = BTreeMap::new();
            for a in answers.values() {
                *self.stats.place_answers.entry(a.kind).or_default() += 1;
            }
            let behind = |s: &Self, f: usize, solved: &[usize], changed: &[usize]| {
                let given = s.places.seeds[f].iter().map(|x| x.func);
                let mut deps = s.places.found[f].callees.iter().copied().chain(given);
                deps.any(|g| changed[g as usize] > solved[f])
            };
            let open = (0..n)
                .filter(|&f| fresh[f] || behind(self, f, &solved, &changed))
                .count() as u64;
            if open == 0 {
                break;
            }
            if pass == last_pass {
                self.stats.place_pass_limit = open;
            }
            self.stats.place_passes += 1;
            let mut done = 0;
            if self.has_threads() {
                let of = |comp: &Vec<u32>| {
                    comp.iter()
                        .any(|&f| fresh[f as usize] || behind(self, f as usize, &solved, &changed))
                };
                let always = comps.iter().map(of).collect();
                let of = |(comp, ci): (&Vec<u32>, u32)| {
                    let given = comp
                        .iter()
                        .flat_map(|&f| self.places.seeds[f as usize].iter().map(|x| x.func));
                    let called = comp
                        .iter()
                        .flat_map(|&f| self.places.found[f as usize].callees.iter().copied());
                    given
                        .chain(called)
                        .filter(|g| comp_of[*g as usize] < ci)
                        .collect()
                };
                let decide = comps.iter().zip(0..).map(of).collect();
                let of_pass;
                (of_pass, done) = self.solve_pass(Plan {
                    comps,
                    comp_of,
                    calls,
                    always,
                    decide,
                    compare: true,
                });
                for (ci, new) in of_pass {
                    clock += 1;
                    self.stats.place_solves += new.len() as u64;
                    for (&f, new) in comps[ci].iter().zip(new) {
                        solved[f as usize] = clock;
                        if new {
                            changed[f as usize] = clock;
                        }
                    }
                }
            }
            for (ci, comp) in comps.iter().enumerate().skip(done) {
                if !comp
                    .iter()
                    .any(|&f| fresh[f as usize] || behind(self, f as usize, &solved, &changed))
                {
                    continue;
                }
                clock += 1;
                self.stats.place_solves += comp.len() as u64;
                // The component starts from empty summaries: a place that
                // gets one more function takes back what was sure before.
                let before: Vec<Option<Summary<W>>> = comp
                    .iter()
                    .map(|&f| self.summaries[f as usize].clone())
                    .collect();
                self.solve_component(ci, comps.len(), comp);
                for (&f, old) in comp.iter().zip(&before) {
                    solved[f as usize] = clock;
                    let same = match (&self.summaries[f as usize], old) {
                        (Some(new), Some(old)) => new.same(old),
                        (new, old) => new.is_none() && old.is_none(),
                    };
                    if !same {
                        changed[f as usize] = clock;
                    }
                }
            }
        }
        self.stats.place_seeds = self.places.seeds.iter().map(|s| s.len() as u64).sum();
    }

    /// Add the places that do not tell a function to the calls that read
    /// them, and mark the functions with these calls (they can call
    /// themselves) and their callers. A place that very many functions call
    /// is left out: it gives a thing that all of them need, like the handle
    /// of a database, and each caller up to the start of the program would
    /// carry the call. The copies of a function, one for each type argument
    /// or for each caller, count as the one function that the source has. A
    /// place whose functions differ, but only one of them fits each call,
    /// tells the function: no caller is needed.
    fn carry_more(&mut self, table: &Table, fresh: &mut [bool]) {
        let prog = self.prog;
        let Places { found, carried, .. } = &mut self.places;
        let signatures = &self.setup.signatures;
        let mut readers: BTreeMap<Place, BTreeSet<(&str, u32)>> = BTreeMap::new();
        let mut asks: BTreeMap<Place, BTreeSet<Call>> = BTreeMap::new();
        for ((f, x), open) in prog
            .funcs
            .iter()
            .zip(found.iter())
            .zip(&self.open_signatures)
        {
            let source = if f.line == 0 {
                f.name.as_str()
            } else {
                f.file.as_str()
            };
            for (b, path) in &x.open {
                let Some(p) = Place::object(*path) else {
                    continue;
                };
                readers.entry(p).or_default().insert((source, f.line));
                asks.entry(p)
                    .or_default()
                    .insert(open_call(open, (*b, *path)));
            }
        }
        let differs = |p: &Place| {
            asks[p]
                .iter()
                .any(|call| table.differs(*p, &|g| signatures.fits(g, call)))
        };
        let mut read: BTreeMap<Place, usize> =
            readers.into_iter().map(|(p, all)| (p, all.len())).collect();
        let mut tables: BTreeMap<Place, bool> = BTreeMap::new();
        let mut in_big_table = |p: &Place| {
            p.tables().any(|t| {
                !carried.contains(&t)
                    && *tables
                        .entry(t)
                        .or_insert_with(|| table.functions(t, &|_| true).0.len() > BIG_TABLE)
            })
        };
        read.retain(|p, _| !carried.contains(p) && !in_big_table(p) && differs(p));
        for (place, functions) in &read {
            let how = if *functions > CARRIED_CALLS {
                "each call gets all of them"
            } else {
                "the callers say which one runs"
            };
            let name = path_token(prog, &place.path());
            eprintln!("flow: the objects hold different functions at {name}, {functions} functions call them: {how}");
        }
        read.retain(|_, functions| *functions <= CARRIED_CALLS);
        if read.is_empty() {
            return;
        }
        let calls = |x: &Found| {
            x.open
                .iter()
                .any(|(_, p)| Place::object(*p).is_some_and(|p| read.contains_key(&p)))
        };
        let calls: Vec<bool> = found.iter().map(calls).collect();
        for ((x, own), fresh) in found.iter().zip(&calls).zip(fresh) {
            *fresh |= *own || x.callees.iter().any(|g| calls[*g as usize]);
        }
        carried.extend(read.into_keys());
    }

    /// Why the call site `si` of `at` calls `callee`, when a shared place
    /// gave this function to `owner` (or to `at` itself).
    pub(super) fn place_text(&self, owner: u32, at: u32, si: u32, callee: u32) -> String {
        let site = &self.prog.funcs[at as usize].flow.sites[si as usize];
        if site.dispatch() != crate::proto::Dispatch::FuncValue {
            return String::new();
        }
        let mut seeds = [owner, at]
            .into_iter()
            .flat_map(|f| &self.places.seeds[f as usize]);
        let Some(s) = seeds.find(|s| s.func == callee) else {
            return String::new();
        };
        let path = s.place.path();
        let field = path
            .items()
            .iter()
            .rev()
            .find(|c| c.kind() == ContentKind::Field);
        match (s.place, field) {
            (Place::Global(v, _), _) if self.prog.start_lists.has(v) => {
                ", the code that makes the start gives this function to it".to_string()
            }
            (Place::Global(v, _), _) => {
                format!(
                    ", the variable {} holds this function",
                    self.prog.symbols[v as usize]
                )
            }
            (_, Some(x)) => {
                format!(
                    ", the field {} holds this function",
                    self.prog.field_name(x.payload())
                )
            }
            _ => String::new(),
        }
    }

    /// The function values without a body in the program: a library function
    /// that the code passes or stores. Their name is not in the facts, so no
    /// call through such a value is followed.
    pub fn values_without_body(&self) -> u64 {
        let known: std::collections::HashSet<&str> =
            self.prog.funcs.iter().map(|f| f.iid.as_str()).collect();
        let nodes = self.prog.funcs.iter().flat_map(|f| &f.flow.nodes);
        nodes
            .filter(|x| x.kind() == NodeKind::NodeFuncRef && !known.contains(x.func.as_str()))
            .count() as u64
    }

    /// The calls of function values, by what the solve knows of the value.
    pub fn value_call_census(&self) -> BTreeMap<&'static str, u64> {
        let mut out = BTreeMap::new();
        for c in self.places.found.iter().flat_map(|x| &x.calls) {
            let kind = match c {
                _ if c.funcs > 0 => "known",
                _ if c.open => "given_by_the_caller",
                _ if c.global => "variable",
                _ if c.unknown => "unknown_object",
                _ => "nothing",
            };
            *out.entry(kind).or_default() += 1;
        }
        out
    }

    pub(super) fn places_done(&mut self, f: u32, found: Option<Box<Found>>) {
        let Some(found) = found else { return };
        let at = self.at(f);
        for w in &found.wants {
            if let (Port::Node(n), true) =
                (w.at, w.from.iter().any(|p| matches!(p, Place::Object(_))))
            {
                self.places.asked[at].insert((n, w.path));
            }
        }
        self.places.found[at] = *found;
        self.places.told[at] = true;
    }
}
