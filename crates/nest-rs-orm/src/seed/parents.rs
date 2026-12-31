//! [`Parents`] — the rows that those of one call point to by one relation.

use std::sync::Arc;

/// The rows that those of one call point to by one relation, in turn.
pub struct Parents<T> {
    rows: Arc<Vec<T>>,
    turns: Turns,
}

impl<T> Parents<T> {
    pub(super) fn new(rows: Arc<Vec<T>>, turns: Turns) -> Self {
        Self { rows, turns }
    }

    /// The one that the row at `place` points to.
    pub fn at(&self, place: usize) -> &T {
        &self.rows[self.turns.at(place)]
    }
}

/// Which row of a list each of a call points to.
#[derive(Clone, Copy)]
pub(super) struct Turns {
    of: usize,
    /// After how many rows it and the lists before it start again together.
    together: usize,
    /// How many rows it takes to meet each choice of the lists before it.
    pub(super) all: usize,
}

impl Turns {
    /// Those of a list of `of` rows, where the ones before it take `before` rows to meet.
    pub(super) fn new(before: usize, of: usize) -> Self {
        let mut multiples = (1..=of).map(|times| before.saturating_mul(times));
        Self {
            of,
            together: multiples.find(|rows| rows % of == 0).unwrap_or(usize::MAX),
            all: before.saturating_mul(of),
        }
    }

    /// The place in the list of the one the row at `place` points to: the next one each time, and one
    /// further each time the lists start again together, which would meet as they did. One that comes
    /// after others starts one further, so that a list chosen among twice starts with two rows.
    pub(super) fn at(self, place: usize) -> usize {
        let place = place % self.all;
        let after = usize::from(self.all > self.of);
        (place + place / self.together + after) % self.of
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn three_lists_meet_in_every_way_as_soon_as_they_can() {
        for size in 0..6_usize.pow(3) {
            let (a, b, c) = (size % 6 + 1, size / 6 % 6 + 1, size / 36 + 1);
            let first = Turns::new(1, a);
            let second = Turns::new(first.all, b);
            let third = Turns::new(second.all, c);
            let met = |place| (first.at(place), second.at(place), third.at(place));
            let once: HashSet<_> = (0..a * b * c).map(met).collect();
            assert_eq!(once.len(), a * b * c, "{a} {b} {c}");
            assert_eq!(met(a * b * c), met(0));
            assert!((0..a).all(|place| first.at(place) == place));
        }
    }
}
