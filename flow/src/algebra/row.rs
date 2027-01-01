//! Rows and their composition.

use super::content::{Content, Path};
use super::labels::Labels;
use super::port::Port;
use super::weight::{Guess, Weight};
use std::cmp::Ordering;

/// A set of taint kinds, one bit each.
pub type KindSet = u32;

/// Index into the derivation arena.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct DerivId(pub u32);

impl DerivId {
    pub const NONE: DerivId = DerivId(u32::MAX);
    pub fn is_none(self) -> bool {
        self == DerivId::NONE
    }
}

/// The weight and the proof of a row for a set of kinds. The kinds of one row
/// are split in disjoint groups; kinds in a group share weight and proof.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Group<W> {
    pub mask: KindSet,
    pub w: W,
    /// The derivation of the first row of a product.
    pub proof: DerivId,
    /// The derivation of the second row of a product (a callee row).
    pub via: DerivId,
}

impl<W: Weight> Group<W> {
    pub fn new(mask: KindSet, w: W) -> Group<W> {
        Group {
            mask,
            w,
            proof: DerivId::NONE,
            via: DerivId::NONE,
        }
    }
}

/// Merge groups that agree and sort them, so equal rows are equal values.
fn canon<W: Weight>(mut gs: Vec<Group<W>>) -> Vec<Group<W>> {
    gs.retain(|g| g.mask != 0);
    // cheap first: two weights that are not equal are compared by their sets
    let same = |a: &Group<W>, b: &Group<W>| a.proof == b.proof && a.via == b.via && a.w == b.w;
    let is_new = |i: usize| !gs[..i].iter().any(|g| same(g, &gs[i]));
    if gs.windows(2).all(|g| g[0].mask < g[1].mask) && (1..gs.len()).all(is_new) {
        return gs;
    }
    let mut out: Vec<Group<W>> = Vec::new();
    for g in gs {
        if let Some(o) = out.iter_mut().find(|o| same(o, &g)) {
            o.mask |= g.mask;
        } else {
            out.push(g);
        }
    }
    out.sort_by_key(|g| g.mask);
    out
}

/// The groups with the kinds that each of them stands for: the first group
/// that has a kind counts for it.
fn by_kinds<W>(gs: &[Group<W>]) -> impl Iterator<Item = (KindSet, &Group<W>)> {
    let mut seen = 0;
    gs.iter().filter_map(move |g| {
        let mask = g.mask & !seen;
        seen |= g.mask;
        (mask != 0).then_some((mask, g))
    })
}

fn kinds<W>(gs: &[Group<W>]) -> KindSet {
    gs.iter().fold(0, |m, g| m | g.mask)
}

/// The groups of both lists; `both` gives the group of the kinds that the two
/// lists share.
fn merge<W: Weight>(
    a: &[Group<W>],
    b: &[Group<W>],
    both: impl Fn(&Group<W>, &Group<W>) -> Group<W>,
) -> Vec<Group<W>> {
    let (in_a, in_b) = (kinds(a), kinds(b));
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    for (m, x) in by_kinds(a) {
        out.push(Group {
            mask: m & !in_b,
            ..x.clone()
        });
        for (n, y) in by_kinds(b).filter(|(n, _)| m & n != 0) {
            out.push(Group {
                mask: m & n,
                ..both(x, y)
            });
        }
    }
    out.extend(by_kinds(b).map(|(n, y)| Group {
        mask: n & !in_a,
        ..y.clone()
    }));
    canon(out)
}

/// Keep, per kind, the cheaper of the two. On a tie the first one stays.
pub fn join_groups<W: Weight>(a: &[Group<W>], b: &[Group<W>]) -> Vec<Group<W>> {
    let _t = crate::probe::Timer::begin(crate::probe::Event::WeightJoin);
    merge(a, b, |x, y| {
        if y.w.cost_cmp(&x.w) == Ordering::Less {
            y.clone()
        } else {
            x.clone()
        }
    })
}

/// Join two group lists per kind with the PLUS of the weights: either way
/// holds, so the weight holds the minimal guess sets of both ways and the
/// cheapest set decides the tier. The proof and the derivation of the
/// cheaper way stay (the route follows it).
pub fn plus_groups<W: Weight>(a: &[Group<W>], b: &[Group<W>]) -> Vec<Group<W>> {
    let _t = crate::probe::Timer::begin(crate::probe::Event::WeightJoin);
    merge(a, b, |x, y| {
        let (win, lose) = if y.w.cost_cmp(&x.w) == Ordering::Less {
            (y, x)
        } else {
            (x, y)
        };
        Group {
            w: win.w.join(&lose.w),
            ..win.clone()
        }
    })
}

/// The kinds of the product: a kind passes if it passes both sides.
pub fn times_groups<W: Weight>(a: &[Group<W>], b: &[Group<W>]) -> Vec<Group<W>> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let m = x.mask & y.mask;
            if m != 0 {
                out.push(Group {
                    mask: m,
                    w: x.w.times(&y.w),
                    proof: x.proof,
                    via: y.proof,
                });
            }
        }
    }
    canon(out)
}

/// What a row is, apart from its weights. The route marks are not part
/// of the key: they come from the row's guess weight (the `RemoteResult`
/// and `CallbackResult` guesses), and the weight is not part of the key
/// either — rows that share a key join their weights, so a marked chain
/// and a clean one into the same node are one fact whose weight keeps
/// both the guess sets and the clean set.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct RowKey {
    pub in_port: Port,
    pub in_path: Path,
    pub out_port: Port,
    pub out_path: Path,
    pub keeps: bool,
}

/// `in_port.in_path -> out_port.out_path`: remove `in_path`, then add
/// `out_path`. With `keeps`, the part below `in_path` moves to below
/// `out_path`. Without it, any taint at `in_path` taints the whole of
/// `out_path`.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Row<W> {
    pub in_port: Port,
    pub in_path: Path,
    pub out_port: Port,
    pub out_path: Path,
    pub keeps: bool,
    pub groups: Vec<Group<W>>,
    /// The label facts of the value this row moves (see `labels::Labels`).
    /// Not part of the key: rows that share a key join their labels, so the
    /// path and pair limits are unchanged.
    pub labels: Labels,
}

impl<W: Weight> Row<W> {
    pub fn new(
        in_port: Port,
        in_path: Path,
        out_port: Port,
        out_path: Path,
        keeps: bool,
        groups: Vec<Group<W>>,
    ) -> Row<W> {
        // A row that does not keep the value reads everything below its
        // input path: the open flag is part of its normal form.
        let in_path = if keeps { in_path } else { in_path.with_rest() };
        Row {
            in_port,
            in_path,
            out_port,
            out_path,
            keeps,
            groups: canon(groups),
            labels: Labels::none(),
        }
    }

    /// The identity row of a port, for the given kinds.
    pub fn identity(port: Port, kinds: KindSet) -> Row<W> {
        Row::new(
            port,
            Path::EMPTY,
            port,
            Path::EMPTY,
            true,
            vec![Group::new(kinds, W::one())],
        )
    }

    pub fn key(&self) -> RowKey {
        RowKey {
            in_port: self.in_port,
            in_path: self.in_path,
            out_port: self.out_port,
            out_path: self.out_path,
            keeps: self.keeps,
        }
    }

    pub fn mask(&self) -> KindSet {
        kinds(&self.groups)
    }

    /// Keep only these kinds. `None` when no kind is left.
    pub fn restrict(self, kinds: KindSet) -> Option<Row<W>> {
        let row = self.each_group(|g| g.mask &= kinds);
        (!row.groups.is_empty()).then_some(row)
    }

    /// Multiply the weight of each group by `w`.
    pub fn times_weight(self, w: &W) -> Row<W> {
        self.each_group(|g| g.w = g.w.times(w))
    }

    /// Set the proof of each group with `f(old proof)`.
    pub fn map_proofs(self, mut f: impl FnMut(DerivId, DerivId) -> DerivId) -> Row<W> {
        self.each_group(|g| (g.proof, g.via) = (f(g.proof, g.via), DerivId::NONE))
    }

    fn each_group(mut self, change: impl FnMut(&mut Group<W>)) -> Row<W> {
        self.groups.iter_mut().for_each(change);
        self.groups = canon(self.groups);
        self
    }

    /// Whether `self` already holds everything `other` brings: per kind,
    /// the weight of `other` is not cheaper than the one `self` holds
    /// (`join_groups` picks the stored one on such a tie), and the labels
    /// of `self` already cover `other`'s. Joining such an arrival changes
    /// nothing — `join_in` rejects it — so the arrival need not be
    /// stamped, counted or pushed.
    pub fn dominates(&self, other: &Self) -> bool {
        self.dominates_stamped_parts(&other.groups, &other.labels, &W::one())
    }

    /// Like `dominates`, but the groups of `other` count at their stamped
    /// form: each weight times `stamped` (the wide rows carry the
    /// `Widened` guess and a cut proof, and the stamp does not change the
    /// key), so the test runs before the stamp is built. A deep row that
    /// the body re-derives on every apply arrives unstamped and cheaper
    /// than its stored stamped form.
    pub fn dominates_stamped(&self, other: &Self, stamped: &W) -> bool {
        self.dominates_stamped_parts(&other.groups, &other.labels, stamped)
    }

    /// `dominates_stamped` for an arrival that is not built as a row yet:
    /// the same test over the arrival's groups and labels, so the caller
    /// need not clone the groups of an arrival the test rejects.
    pub fn dominates_stamped_parts(
        &self,
        groups: &[Group<W>],
        labels: &Labels,
        stamped: &W,
    ) -> bool {
        groups
            .iter()
            .all(|g| self.holds_weight(g.mask, &g.w.times(stamped)))
            && self.labels.join(labels) == self.labels
    }

    /// `dominates` for the weights only.
    pub fn dominates_weights(&self, groups: &[Group<W>]) -> bool {
        groups.iter().all(|g| self.holds_weight(g.mask, &g.w))
    }

    fn holds_weight(&self, mask: KindSet, w: &W) -> bool {
        mask & !kinds(&self.groups) == 0
            && by_kinds(&self.groups)
                .all(|(m, o)| m & mask == 0 || w.cost_cmp(&o.w) != Ordering::Less)
    }

    /// Join `other` into this row (same key). Returns true if this row changed.
    pub fn join_in(&mut self, other: &Row<W>) -> bool {
        debug_assert_eq!(self.key(), other.key());
        let labels = self.labels.join(&other.labels);
        if self.dominates(other) {
            return false;
        }
        self.groups = join_groups(&self.groups, &other.groups);
        self.labels = labels;
        true
    }

    pub fn same_content(&self, other: &Row<W>) -> bool {
        self.key() == other.key()
            && same_weights(&self.groups, &other.groups)
            && self.labels == other.labels
    }
}

/// Equal masks and weights; proofs do not count.
pub fn same_weights<W: Weight>(a: &[Group<W>], b: &[Group<W>]) -> bool {
    kinds(a) == kinds(b)
        && by_kinds(a).all(|(m, x)| by_kinds(b).all(|(n, y)| m & n == 0 || x.w == y.w))
}

/// The product "first `a`, then `b`". It is the only place where prefix rules
/// live. `None` is the zero: the two rows do not meet.
///
/// `a` and `b` meet when the output port of `a` is the input port of `b` and
/// the output path of `a` and the input path of `b` match as prefixes:
/// - `a` writes deeper than `b` reads: the rest stays below the output of `b`
///   (a store, then a load of the same content, is the identity). A row that
///   does not keep the value reads all that is below its input path, so the
///   rest is dropped;
/// - `a` writes shallower than `b` reads: the input of the product grows by
///   the part that `b` reads below (the origin path grows);
/// - an open path (`.*`) meets each path below its head.
pub fn compose<W: Weight>(a: &Row<W>, b: &Row<W>) -> Option<Row<W>> {
    compose_traced(a, b).map(|(r, _)| r)
}

/// `compose`, and the port where a path was cut at `K`, if one was. The cut
/// is in the weight as the guess `Widened`; the port is for the proof.
pub fn compose_traced<W: Weight>(a: &Row<W>, b: &Row<W>) -> Option<(Row<W>, Option<Port>)> {
    if a.out_port != b.in_port {
        return None;
    }
    compose_joined(a, b)
}

/// Do two rows have a product (see `compose`)?
pub fn composes<W: Weight>(a: &Row<W>, b: &Row<W>) -> bool {
    a.out_port == b.in_port && a.mask() & b.mask() != 0 && joined_paths(a, b).is_some()
}

/// The paths of the product of two rows whose ports are joined: the input path,
/// the output path, whether it keeps the value, and the port of a path that was
/// cut.
fn joined_paths<W: Weight>(a: &Row<W>, b: &Row<W>) -> Option<(Path, Path, bool, Option<Port>)> {
    let (aout, bin) = (a.out_path, b.in_path);
    if !aout.meets(bin) {
        return None;
    }
    let mut cut_at: Option<Port> = None;
    let in_path;
    let out_path;
    let keeps;
    if aout.len() >= bin.len() {
        let rho = aout.suffix(bin.len());
        if let Some(part) = rho.items().first() {
            if b.labels.itself_only || (b.labels.no_parts && part.is_part_of_object()) {
                return None;
            }
        }
        // The product leaves out what `b` leaves out below the value of `a`.
        // Something unknown below the output of `a` has no such place.
        let below = |p: Path| {
            if aout.rest() {
                p
            } else {
                p.read_by(&bin, rho.items())
            }
        };
        if bin.rest() {
            // `b` reads everything below its input path.
            in_path = if a.keeps {
                below(a.in_path).with_rest()
            } else {
                a.in_path
            };
            out_path = b.out_path;
            keeps = false;
        } else {
            if b.keeps {
                let (mut p, cut) = b.out_path.concat(rho);

                if cut {
                    cut_at = Some(b.out_port);
                } else if !a.keeps && !b.out_path.rest() {
                    p = p.also_without(&bin, rho.items());
                }
                in_path = if a.keeps { below(a.in_path) } else { a.in_path };
                out_path = p;
                keeps = a.keeps;
            } else {
                // `b` does not keep the value: it reads all that is below.
                in_path = if a.keeps {
                    below(a.in_path).with_rest()
                } else {
                    a.in_path
                };
                out_path = b.out_path;
                keeps = false;
            }
        }
    } else {
        let sigma = bin.suffix(aout.len());
        // The data is at an unknown place of the value that `b` reads. It is at
        // none of the places that `a` and `b` leave out there.
        let without = |p: Path| match p.rest() {
            true => p,
            false => p.also_without(&aout, sigma.items()).also_without(&bin, &[]),
        };
        if aout.rest() {
            // Something unknown below the output of `a`: the product reads
            // the whole input below and gives an open output.
            in_path = if a.keeps {
                a.in_path.with_rest()
            } else {
                a.in_path
            };
            out_path = if b.keeps {
                without(b.out_path).with_rest()
            } else {
                b.out_path
            };
            keeps = false;
        } else if a.keeps {
            if a.in_path.leaves_out(sigma.items()) {
                return None;
            }
            let (p, cut) = a.in_path.concat(sigma);
            if cut {
                cut_at = Some(a.in_port);
            }
            in_path = p;
            out_path = b.out_path;
            keeps = b.keeps;
        } else {
            in_path = a.in_path;
            out_path = if b.keeps {
                without(b.out_path)
            } else {
                b.out_path
            };
            keeps = false;
        }
    }
    Some((in_path, out_path, keeps, cut_at))
}

/// `compose_traced` for a caller that has joined the output port of `a` to
/// the input port of `b`: an argument node to the parameter it goes into.
pub fn compose_joined<W: Weight>(a: &Row<W>, b: &Row<W>) -> Option<(Row<W>, Option<Port>)> {
    let (aout, bin) = (a.out_path, b.in_path);
    let (in_path, out_path, keeps, cut_at) = joined_paths(a, b)?;
    let groups = times_groups(&a.groups, &b.groups);
    if groups.is_empty() {
        return None;
    }
    let mut row = Row::new(a.in_port, in_path, b.out_port, out_path, keeps, groups);
    row.labels = a.labels.then(&b.labels);
    row.labels.no_parts |= a.keeps && b.labels.no_parts;
    row.labels.itself_only |= a.keeps && b.labels.itself_only;
    // The mark `copied` is about the value that the row moves, not about its
    // parts. A pointer that is read out of a copied struct, or that lies in one,
    // still leads to the same object.
    if a.keeps && b.keeps && !aout.rest() && !bin.rest() {
        row.labels.copied = match aout.len().cmp(&bin.len()) {
            std::cmp::Ordering::Less => b.labels.copied,
            std::cmp::Ordering::Greater => a.labels.copied,
            std::cmp::Ordering::Equal => a.labels.copied || b.labels.copied,
        };
    }

    if cut_at.is_some() {
        row = row.times_weight(&W::guess(Guess::Widened));
    }
    Some((row, cut_at))
}

/// A load row: `to = from.c`.
pub fn load_row<W: Weight>(from: Port, c: Content, to: Port, kinds: KindSet) -> Row<W> {
    Row::new(
        from,
        Path::of(&[c]),
        to,
        Path::EMPTY,
        true,
        vec![Group::new(kinds, W::one())],
    )
}

/// A store row: `to.c = from`.
pub fn store_row<W: Weight>(from: Port, c: Content, to: Port, kinds: KindSet) -> Row<W> {
    Row::new(
        from,
        Path::EMPTY,
        to,
        Path::of(&[c]),
        true,
        vec![Group::new(kinds, W::one())],
    )
}

/// A copy row: the value is the same.
pub fn copy_row<W: Weight>(from: Port, to: Port, kinds: KindSet) -> Row<W> {
    Row::new(
        from,
        Path::EMPTY,
        to,
        Path::EMPTY,
        true,
        vec![Group::new(kinds, W::one())],
    )
}

/// A derive row: any part of `from` taints the whole of `to`.
pub fn derive_row<W: Weight>(from: Port, to: Port, kinds: KindSet) -> Row<W> {
    Row::new(
        from,
        Path::DEEP,
        to,
        Path::EMPTY,
        false,
        vec![Group::new(kinds, W::one())],
    )
}
