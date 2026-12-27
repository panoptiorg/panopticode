//! A fact with an open path says that a value can be at each place below the
//! path. A guess that the value is at one of these places adds nothing: what
//! its readers get, the readers of the open path get too. The solver does not
//! follow it.
//!
//! The rule is for data. A function value and an object that a caller gives
//! can lead to a call, and a call needs the exact place of the function. The
//! cut form of such a value has no exact place any more.

use super::*;

/// Does the row bring data only, or the cut form of a value?
fn is_data<W: Weight>(r: &Row<W>) -> bool {
    match r.in_port {
        Port::Src(..) | Port::Endpoint(..) => true,
        Port::Return(_) => false,
        _ => !r.keeps,
    }
}

/// The keys of the rows that can cover the row: the same input and the same
/// output port, and an open path above its own path.
fn wider_keys<W: Weight>(r: &Row<W>) -> impl Iterator<Item = RowKey> {
    let (key, path) = (r.key(), r.out_path);
    let heads = 0..path.len() + !path.rest() as usize;
    heads.map(move |n| RowKey {
        out_path: Path::from_items(&path.items()[..n], true).0,
        ..key
    })
}

/// Does the row `wide` say all that the row says, with a write at this depth?
/// `checked`: a value can have the name of a check that it passed. When free
/// text can come with the wide row, such a name says nothing more: its readers
/// get the free text too.
fn covers<W: Weight>(wide: &Row<W>, r: &Row<W>, write_depth: u8, checked: bool) -> bool {
    let mut labels = Labels {
        write_depth: write_depth.min(wide.out_path.len() as u8 + 1),
        ..r.labels
    };
    if checked && !wide.labels.ty_clear {
        labels.ty_add = wide.labels.ty_add;
    }
    wide.keeps == r.keeps
        && r.out_path.covered_by(&wide.out_path)
        && wide.dominates_stamped_parts(&r.groups, &labels, &W::one())
}

fn is_guess<W: Weight>(r: &Row<W>) -> bool {
    r.groups.iter().all(|g| g.w != W::one())
}

/// Take away the rows that another row covers. `checked`: see `covers`.
pub(super) fn drop_covered<W: Weight>(rows: &mut BTreeMap<RowKey, Row<W>>, checked: bool) {
    let open: HashSet<(Port, Port)> = rows
        .keys()
        .filter(|k| k.out_path.rest())
        .map(|k| (k.in_port, k.out_port))
        .collect();
    let covered: Vec<RowKey> = rows
        .values()
        .filter(|r| open.contains(&(r.in_port, r.out_port)) && is_data(r) && is_guess(r))
        .filter(|r| {
            wider_keys(r).any(|k| {
                rows.get(&k)
                    .is_some_and(|w| covers(w, r, r.labels.write_depth, checked))
            })
        })
        .map(Row::key)
        .collect();
    for key in covered {
        rows.remove(&key);
    }
}

impl<'a, W: Weight> Local<'a, W> {
    /// The wide fact that covers the row, a guess: the row joins it, and the
    /// wide fact takes its moments and its writes.
    pub(super) fn covered_by(&mut self, r: &Row<W>) -> Option<RowKey> {
        let candidate = self.limits.skip_covered
            && self.open_pairs.contains(&(r.in_port, r.out_port))
            && is_data(r)
            && is_guess(r)
            && !self.facts.contains_key(&r.key());
        if !candidate {
            return None;
        }
        let checked = self.limits.checked_places;
        let with_less = |k: RowKey| {
            let out_path = self.left_out.get(&k).copied();
            [Some(k), out_path.map(|out_path| RowKey { out_path, ..k })]
        };
        let wide = wider_keys(r)
            .flat_map(with_less)
            .flatten()
            .find(|k| self.facts.get(k).is_some_and(|w| covers(w, r, 0, checked)));
        self.stats.covered_arrivals += wide.is_some() as u64;
        wide
    }

    /// A new wide fact takes the place of the guesses that it covers.
    pub(super) fn take_in_covered(&mut self, wide: &RowKey) {
        let (Port::Node(n), true, true) = (
            wide.out_port,
            wide.out_path.rest(),
            self.limits.skip_covered,
        ) else {
            return;
        };
        let Some(w) = self.facts.get(wide).filter(|w| is_data(w)) else {
            return;
        };
        let cost = Self::cost(w);
        let ends = |k: &RowKey| {
            (k.keeps, k.in_path) == (wide.keeps, wide.in_path) && k.in_port == wide.in_port
        };
        let same =
            |k: &RowKey| ends(k) && k.out_port == wide.out_port && k.out_path != wide.out_path;
        let checked = self.limits.checked_places;
        let narrow = |k: &RowKey| {
            self.facts
                .get(k)
                .is_some_and(|r| is_guess(r) && covers(w, r, 0, checked))
        };
        let covered: Vec<RowKey> = self.at[n as usize]
            .iter()
            .filter(|k| same(k) && narrow(k))
            .copied()
            .collect();
        for k in covered {
            let (since, write) = (self.since_of(&k), self.write_of(&k));
            self.takes_data(&k, None);
            self.drop_key(&k);
            let now = (
                std::mem::replace(&mut self.now, since),
                std::mem::replace(&mut self.cur_write, write),
            );
            self.note_since(wide, cost);
            self.note_written(*wide, cost);
            (self.now, self.cur_write) = now;
            self.data = Since::ANY;
            self.stats.covered_facts += 1;
        }
    }
}
