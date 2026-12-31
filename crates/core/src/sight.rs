//! Whether enough of what programs write is seen to say that they are being watched.

/// This many more looks have to go one way than the other before the answer changes.
const SURE: u32 = 20;

/// Losing some events on a busy PC is normal. Losing most of them, look after look, is being blind.
#[derive(Default)]
pub struct Sight {
    /// Up with every look that lost most events, down with every other.
    misses: u32,
    blind: bool,
}

impl Sight {
    /// Takes the events seen and lost since the last look.
    pub fn look(&mut self, seen: u64, lost: u64) {
        if lost > seen {
            self.misses = (self.misses + 1).min(SURE);
        } else if seen > 0 {
            self.misses = self.misses.saturating_sub(1);
        }
        match self.misses {
            0 => self.blind = false,
            SURE => self.blind = true,
            _ => {}
        }
    }

    pub fn blind(&self) -> bool {
        self.blind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looks(sight: &mut Sight, times: u32, seen: u64, lost: u64) -> bool {
        (0..times).for_each(|_| sight.look(seen, lost));
        sight.blind()
    }

    #[test]
    fn losing_most_events_for_minutes_is_blind() {
        let mut s = Sight::default();
        assert!(!looks(&mut s, SURE - 1, 3, 54));
        assert!(looks(&mut s, 1, 3, 54));
    }

    #[test]
    fn one_good_look_in_between_does_not_hide_it() {
        let mut s = Sight::default();
        looks(&mut s, SURE / 2, 0, 50);
        looks(&mut s, 1, 500, 0);
        assert!(looks(&mut s, SURE / 2 + 1, 0, 50));
    }

    #[test]
    fn a_busy_pc_that_loses_some_is_not_blind() {
        assert!(!looks(&mut Sight::default(), SURE * 10, 90_000, 4_000));
    }

    #[test]
    fn a_quiet_pc_says_nothing_either_way() {
        let mut s = Sight::default();
        assert!(!looks(&mut s, SURE * 10, 0, 0));
        looks(&mut s, SURE, 0, 50);
        assert!(looks(&mut s, SURE * 10, 0, 0));
    }

    #[test]
    fn sees_again_only_after_minutes_of_seeing() {
        let mut s = Sight::default();
        looks(&mut s, SURE * 10, 0, 50);
        assert!(looks(&mut s, SURE - 1, 500, 0));
        assert!(!looks(&mut s, 1, 500, 0));
    }
}
