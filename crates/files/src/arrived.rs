//! Which pieces of a file are there. They may come in any order: each goes
//! straight to its place in the file, and only the gaps are remembered.

use fernsicht_proto::{Gap, MAX_GAPS};

use crate::WINDOW;

#[derive(Debug)]
pub struct Arrived {
    total: u32,
    /// One past the last piece that came.
    end: u32,
    /// Pieces before `end` that did not come, as start and end, in order.
    gaps: Vec<(u32, u32)>,
}

impl Arrived {
    pub fn new(total: u32) -> Self {
        Self {
            total,
            end: 0,
            gaps: Vec::new(),
        }
    }

    /// Whether piece `index` is wanted: part of the file, not there yet,
    /// and no further ahead than a sender goes.
    pub fn wants(&self, index: u32) -> bool {
        if index >= self.end {
            return index < self.total && index - self.first_missing() <= WINDOW;
        }
        self.gap_of(index).is_some()
    }

    /// Piece `index`, which is wanted, is there.
    pub fn add(&mut self, index: u32) {
        if index >= self.end {
            if index > self.end {
                self.gaps.push((self.end, index));
            }
            self.end = index + 1;
            return;
        }
        let Some(i) = self.gap_of(index) else { return };
        let (start, end) = self.gaps[i];
        match (start < index, index + 1 < end) {
            (false, false) => drop(self.gaps.remove(i)),
            (false, true) => self.gaps[i].0 = index + 1,
            (true, false) => self.gaps[i].1 = index,
            (true, true) => {
                self.gaps[i].1 = index;
                self.gaps.insert(i + 1, (index + 1, end));
            }
        }
    }

    pub fn complete(&self) -> bool {
        self.end == self.total && self.gaps.is_empty()
    }

    /// What to tell the sender: every piece below the first number is
    /// there but the gaps. With more gaps than fit, it ends at the next.
    pub fn report(&self) -> (u32, u8, [Gap; MAX_GAPS]) {
        let mut named = [Gap::default(); MAX_GAPS];
        for (slot, &(start, end)) in named.iter_mut().zip(&self.gaps) {
            // Never longer than the window (`wants`).
            let count = u16::try_from(end - start).unwrap_or(u16::MAX);
            *slot = Gap { start, count };
        }
        let upto = self.gaps.get(MAX_GAPS).map_or(self.end, |g| g.0);
        (upto, self.gaps.len().min(MAX_GAPS) as u8, named)
    }

    fn first_missing(&self) -> u32 {
        self.gaps.first().map_or(self.end, |g| g.0)
    }

    fn gap_of(&self, index: u32) -> Option<usize> {
        let after = self.gaps.partition_point(|&(start, _)| start <= index);
        after.checked_sub(1).filter(|&i| index < self.gaps[i].1)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn only_wanted_pieces_count() {
        let mut a = Arrived::new(10_000);
        assert!(a.wants(0) && a.wants(WINDOW) && !a.wants(WINDOW + 1));
        a.add(2);
        assert!(a.wants(0) && !a.wants(2) && !a.wants(10_000));
        assert!(!a.complete());
        assert!(Arrived::new(0).complete());
    }

    #[test]
    fn more_gaps_than_fit_end_the_report() {
        let mut a = Arrived::new(1000);
        for i in (0..200).step_by(2) {
            a.add(i);
        }
        let (upto, count, gaps) = a.report();
        assert_eq!(usize::from(count), MAX_GAPS);
        assert_eq!(gaps[0], Gap { start: 1, count: 1 });
        assert_eq!(upto, 2 * MAX_GAPS as u32 + 1);
    }

    proptest! {
        /// In any order, with repeats, it knows what is there.
        #[test]
        fn it_agrees_with_a_plain_set(order in proptest::collection::vec(0u32..60, 0..200)) {
            let mut a = Arrived::new(60);
            let mut there = [false; 60];
            for i in order {
                prop_assert_eq!(a.wants(i), !there[i as usize]);
                a.add(i);
                there[i as usize] = true;
            }
            prop_assert_eq!(a.complete(), there.iter().all(|t| *t));
            let (upto, count, gaps) = a.report();
            for i in 0..upto {
                let missing = gaps[..usize::from(count)]
                    .iter()
                    .any(|g| i >= g.start && i < g.start + u32::from(g.count));
                prop_assert_eq!(missing, !there[i as usize], "piece {}", i);
            }
        }
    }
}
