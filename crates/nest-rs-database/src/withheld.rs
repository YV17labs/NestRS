use std::any::TypeId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

static NEXT_REFUSAL: AtomicU64 = AtomicU64::new(1);

/// A row as one caller's rules were asked of it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AskedRow {
    /// The ability holding those rules, by its id.
    pub ability: u64,
    /// The row's entity.
    pub entity: TypeId,
    /// Its primary key, as its driver spells it.
    pub key: String,
}

/// What a transaction wrote and no other unit reads until it ends: the refusals heard since may
/// rest on it.
pub struct UnreadWrites(AtomicU64);

impl Default for UnreadWrites {
    fn default() -> Self {
        Self(AtomicU64::new(u64::MAX))
    }
}

impl UnreadWrites {
    /// The transaction writes.
    pub fn begin(&self) {
        let next = NEXT_REFUSAL.load(Ordering::Relaxed);
        self.0.fetch_min(next, Ordering::Relaxed);
    }

    /// It committed or rolled back: every unit reads what stands.
    pub fn end(&self) {
        self.0.store(u64::MAX, Ordering::Relaxed);
    }
}

/// The rows a unit reached by another action than `Read`, which the database said its caller may
/// not read, where their own columns do not say it: a reply built from one is refused.
///
/// A block that can be undone holds its own, over those of the unit it sits in. A refusal is
/// told to both as it is heard, since what was read or written can leave a block that is undone,
/// dropped, or still being committed. What takes one back waits for the block to be kept, and
/// takes back no later one.
#[derive(Default)]
pub struct WithheldRows {
    /// Whether each may be read, with the number of the refusal that says no or is taken back;
    /// outside a block, those that may not and no other.
    rows: Mutex<HashMap<AskedRow, (bool, u64)>>,
    /// Those of the unit the block sits in.
    around: OnceLock<Arc<WithheldRows>>,
    /// The writes of the transaction it runs in, once there is one.
    unread: OnceLock<Arc<UnreadWrites>>,
}

impl WithheldRows {
    /// Keep what the database last said of `row`.
    pub fn keep(&self, row: AskedRow, readable: bool) {
        if !readable {
            self.hear(row, false, NEXT_REFUSAL.fetch_add(1, Ordering::Relaxed));
        } else if let Some(refusal) = self.refusal(&row) {
            self.hear(row, true, refusal);
        }
    }

    /// Whether the database last said that `row` may not be read.
    pub fn holds(&self, row: &AskedRow) -> bool {
        self.refusal(row).is_some()
    }

    /// Say that the transaction it runs in, as the `blocks` around it do, holds `unread`.
    pub fn writes(&self, unread: &Arc<UnreadWrites>, blocks: usize) {
        self.unread.get_or_init(|| Arc::clone(unread));
        if blocks > 0
            && let Some(around) = self.around.get()
        {
            around.writes(unread, blocks - 1);
        }
    }

    /// Whether `refusal` may rest on what no other unit reads yet.
    fn rests_on_unread(&self, refusal: u64) -> bool {
        let unread = |writes: &Arc<UnreadWrites>| refusal >= writes.0.load(Ordering::Relaxed);
        self.unread.get().is_some_and(unread)
            || (self.around.get()).is_some_and(|around| around.rests_on_unread(refusal))
    }

    fn refusal(&self, row: &AskedRow) -> Option<u64> {
        // Before those around, to which a block being kept hands its own.
        let own = self.rows().get(row).copied();
        let around = self.around.get().and_then(|around| around.refusal(row));
        match own {
            Some((false, own)) => around.max(Some(own)),
            Some((true, own)) => around.filter(|refusal| *refusal > own),
            None => around,
        }
    }

    fn hear(&self, row: AskedRow, readable: bool, refusal: u64) {
        let around = self.around.get();
        if !readable && let Some(around) = around {
            around.hear(row.clone(), false, refusal);
        }
        let mut rows = self.rows();
        if rows.get(&row).is_some_and(|(_, last)| *last > refusal) {
            return;
        }
        if readable && around.is_none() {
            rows.remove(&row);
        } else {
            rows.insert(row, (readable, refusal));
        }
    }

    /// Whether it holds no row, which most units end by.
    pub fn is_empty(&self) -> bool {
        self.rows().is_empty() && self.around.get().is_none_or(|around| around.is_empty())
    }

    /// Hold these over `around`, those of the unit this block opens in.
    pub(crate) fn open_in(&self, around: Option<Arc<WithheldRows>>) {
        if let Some(around) = around {
            self.around.get_or_init(|| around);
        }
    }

    /// Hand these to the unit the block sits in where the block is `kept`, or forget them. A
    /// refusal is told again: a statement beside the block may have taken it back meanwhile.
    pub(crate) fn settle(&self, kept: bool) {
        let Some(around) = self.around.get() else {
            return;
        };
        // Held throughout: a task of the block finds each row in one or in the other.
        let mut rows = self.rows();
        for (row, (readable, refusal)) in rows.drain().filter(|_| kept) {
            if readable {
                around.hear(row, true, refusal);
            } else {
                around.keep(row, false);
            }
        }
    }

    /// [`settle`](Self::settle), for a unit: what it found readable takes back no refusal resting
    /// on what it could not read, a write of a transaction still open around it.
    pub(crate) fn settle_unit(&self, kept: bool) {
        if let Some(around) = self.around.get() {
            let answered = |refusal| !around.rests_on_unread(refusal);
            self.rows()
                .retain(|_, (readable, refusal)| !*readable || answered(*refusal));
        }
        self.settle(kept);
    }

    fn rows(&self) -> MutexGuard<'_, HashMap<AskedRow, (bool, u64)>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> AskedRow {
        AskedRow {
            ability: 1,
            entity: TypeId::of::<()>(),
            key: "paper".to_owned(),
        }
    }

    fn block_in(unit: &Arc<WithheldRows>) -> WithheldRows {
        let block = WithheldRows::default();
        block.open_in(Some(Arc::clone(unit)));
        block
    }

    #[derive(Clone, Copy, Debug)]
    enum Heard {
        Beside(bool),
        Inside(bool),
    }

    #[test]
    fn a_grant_heard_in_a_block_takes_back_the_refusal_it_answered_and_no_later_one() {
        use Heard::{Beside, Inside};
        for (heard, kept, undone) in [
            ([Inside(true), Beside(false)].as_slice(), true, true),
            (&[Beside(false), Inside(true)], false, true),
            (&[Beside(false), Inside(true), Beside(false)], true, true),
            (&[Inside(false), Beside(true)], true, false),
            (&[Inside(false), Beside(true), Inside(true)], false, false),
            (&[Inside(false), Beside(false), Inside(true)], false, true),
        ] {
            for (settles, refused) in [(true, kept), (false, undone)] {
                let unit = Arc::<WithheldRows>::default();
                let block = block_in(&unit);
                for heard in heard {
                    match *heard {
                        Beside(readable) => unit.keep(asked(), readable),
                        Inside(readable) => block.keep(asked(), readable),
                    }
                }
                assert_eq!(block.holds(&asked()), kept, "in the block, {heard:?}");
                block.settle(settles);
                assert_eq!(unit.holds(&asked()), refused, "kept {settles}, {heard:?}");
            }
        }
    }

    #[test]
    fn a_grant_a_unit_heard_takes_back_no_refusal_resting_on_a_write_it_could_not_read() {
        #[derive(Clone, Copy, Debug)]
        enum Around {
            Refused,
            Writes,
            WritesInABlock,
            Ends,
        }
        use Around::{Ends, Refused, Writes, WritesInABlock};
        for (steps, refused) in [
            ([Refused].as_slice(), false),
            (&[Refused, Writes], false),
            (&[Writes, Refused], true),
            (&[WritesInABlock, Refused], true),
            (&[Writes, Refused, Ends], false),
        ] {
            let around = Arc::<WithheldRows>::default();
            let unread = Arc::<UnreadWrites>::default();
            for step in steps {
                match step {
                    Refused => around.keep(asked(), false),
                    Writes => around.writes(&unread, 0),
                    WritesInABlock => block_in(&around).writes(&unread, 1),
                    Ends => unread.end(),
                }
                if matches!(step, Writes | WritesInABlock) {
                    unread.begin();
                }
            }
            let unit = block_in(&around);
            unit.keep(asked(), true);
            assert!(!unit.holds(&asked()));
            unit.settle_unit(true);
            assert_eq!(around.holds(&asked()), refused, "{steps:?}");
            // What the unit around reads itself takes it back.
            around.keep(asked(), true);
            assert!(!around.holds(&asked()));
        }
    }

    #[test]
    fn a_grant_is_kept_only_over_the_refusal_it_answers() {
        let unit = Arc::<WithheldRows>::default();
        let block = block_in(&unit);
        block.keep(asked(), true);
        assert!(block.is_empty());
        unit.keep(asked(), false);
        unit.keep(asked(), true);
        assert!(unit.is_empty());
    }

    #[test]
    fn a_grant_heard_beside_a_block_takes_back_no_refusal_the_block_is_kept_with() {
        let unit = Arc::<WithheldRows>::default();
        let [hides, reads] = [block_in(&unit), block_in(&unit)];
        hides.keep(asked(), false);
        // As the row stood before the other block is kept.
        reads.keep(asked(), true);
        hides.settle(true);
        reads.settle(true);
        assert!(unit.holds(&asked()));
    }
}
