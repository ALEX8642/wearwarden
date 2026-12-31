use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

const GB: u64 = 1_000_000_000;
const HISTORY_DAYS: usize = 7;
const DAILY_CAP: u64 = 50 * GB;
/// How far over what the user expected is worth saying again.
pub const REALERT_MULTIPLE: u64 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sensitivity {
    Quiet,
    #[default]
    Normal,
    Sensitive,
}

impl Sensitivity {
    /// How many times over normal, and the least that is worth mentioning.
    fn limits(self) -> (u64, u64) {
        match self {
            Self::Quiet => (10, 5 * GB),
            Self::Normal => (5, GB),
            Self::Sensitive => (3, GB / 2),
        }
    }
}

/// What other users see for the same app.
#[derive(Debug, Clone, Copy)]
pub struct Community {
    pub busy_day: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Reason {
    AboveOwnNormal,
    AboveCommunity,
    DailyCap,
}

/// Whether today's writes deserve a look. `history` holds only days the service ran.
/// Community numbers can only add a reason, never remove one.
pub fn judge(
    today: u64,
    history: &[u64],
    community: Option<&Community>,
    excluded: bool,
    sensitivity: Sensitivity,
) -> Option<Reason> {
    let (multiple, floor) = sensitivity.limits();
    if excluded {
        return None;
    }
    if today > DAILY_CAP {
        return Some(Reason::DailyCap);
    }
    if today <= floor {
        return None;
    }
    if history.len() >= HISTORY_DAYS && today > median(history).saturating_mul(multiple) {
        return Some(Reason::AboveOwnNormal);
    }
    let above_others = community.is_some_and(|c| today > c.busy_day.saturating_mul(multiple));
    above_others.then_some(Reason::AboveCommunity)
}

/// The least rewritten in an hour that counts as rewriting going on.
pub const IN_AN_HOUR: u64 = GB / 20;

/// The least rewritten over all of it, and in how many of the hours.
pub const REWRITING_TOTAL: u64 = 2 * GB;
pub const REWRITING_HOURS: usize = 6;

/// Whether rewriting is steady enough to matter, and still going on in the hour `now`. `hours` holds
/// the bytes rewritten in the last 24 hours the PC was awake, by hour. There is no "normal" here:
/// long-lasting waste is still waste. The limits come from the logs in the design; tune them with
/// `examples/replay.rs`.
pub fn is_rewriting(hours: &BTreeMap<u32, u64>, now: u32) -> bool {
    hours.values().sum::<u64>() >= REWRITING_TOTAL
        && hours.values().filter(|h| **h >= IN_AN_HOUR).count() >= REWRITING_HOURS
        && hours.get(&now).is_some_and(|h| *h >= IN_AN_HOUR)
}

/// The least rewritten in a day that counts towards a habit. More than for steady rewriting, where the
/// many hours say something too: ordinary programs have passed 3 GB in one session.
pub const HABIT_A_DAY: u64 = 5 * GB;

/// On this many of the last seven days, today included, a burst is no longer a one-off.
pub const HABIT_DAYS: usize = 5;

/// The days that count towards a habit.
pub fn habit_days(today: u32) -> RangeInclusive<u32> {
    today.saturating_sub(6)..=today
}

/// How many of `days` are in the last week, if they are most of it and today is one, or 0. `days` are
/// those on which a program rewrote at least `HABIT_A_DAY`. It cannot be known why: a program may have
/// a good reason.
pub fn habit(days: &BTreeSet<u32>, today: u32) -> u32 {
    let lately = days.range(habit_days(today)).count();
    if days.contains(&today) && lately >= HABIT_DAYS {
        lately as u32
    } else {
        0
    }
}

fn median(days: &[u64]) -> u64 {
    let mut sorted = days.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    #[test]
    fn own_normal_needs_seven_days() {
        assert_eq!(
            judge(2 * GB, &[GB / 10; 6], None, false, Sensitivity::Normal),
            None
        );
        assert_eq!(
            judge(2 * GB, &[GB / 10; 7], None, false, Sensitivity::Normal),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn typical_is_the_median_not_the_mean() {
        let mut history = [GB / 10; 7];
        history[0] = 100 * GB;
        assert_eq!(
            judge(2 * GB, &history, None, false, Sensitivity::Normal),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn small_writes_never_alert() {
        assert_eq!(judge(GB / 2, &[1; 30], None, false, Sensitivity::Normal), None);
    }
    #[test]
    fn community_applies_without_history() {
        let c = Community { busy_day: GB / 10 };
        assert_eq!(
            judge(2 * GB, &[], Some(&c), false, Sensitivity::Normal),
            Some(Reason::AboveCommunity)
        );
    }
    #[test]
    fn daily_cap() {
        assert_eq!(
            judge(51 * GB, &[], None, false, Sensitivity::Normal),
            Some(Reason::DailyCap)
        );
    }
    #[test]
    fn community_cannot_silence() {
        let c = Community { busy_day: 100 * GB };
        assert_eq!(
            judge(2 * GB, &[GB / 10; 7], Some(&c), false, Sensitivity::Normal),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn excluded_app_has_no_volume_alert() {
        assert_eq!(judge(80 * GB, &[], None, true, Sensitivity::Normal), None);
    }
    #[test]
    fn quiet_needs_more_and_sensitive_needs_less() {
        let h = [GB / 10; 7];
        assert_eq!(judge(4 * GB, &h, None, false, Sensitivity::Quiet), None);
        assert_eq!(judge(GB * 6 / 10, &h, None, false, Sensitivity::Normal), None);
        assert_eq!(
            judge(GB * 6 / 10, &h, None, false, Sensitivity::Sensitive),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn a_habit_is_most_days_of_the_last_week_and_today() {
        let habit = |days: &[u32], today| habit(&days.iter().copied().collect(), today) > 0;
        assert!(habit(&[10, 11, 12, 13, 14], 14));
        assert!(habit(&[8, 9, 11, 13, 14], 14), "days off do not matter");
        assert!(!habit(&[11, 12, 13, 14], 14), "too few");
        assert!(!habit(&[7, 11, 12, 13, 14], 14), "too long ago");
        assert!(!habit(&[9, 10, 11, 12, 13], 14), "not today");
        assert!(!habit(&[10, 12, 13, 14, 15], 14), "the clock was ahead");
    }
    #[test]
    fn rewriting_must_be_large_steady_and_going_on() {
        const MB: u64 = 1_000_000;
        let judge = |hours: &[u64]| {
            let hours: BTreeMap<u32, u64> = (0..).zip(hours.iter().copied()).collect();
            let now = hours.len() as u32 - 1;
            (is_rewriting(&hours, now), is_rewriting(&hours, now + 1))
        };
        assert_eq!(judge(&[400 * MB; 6]), (true, false), "not once it stopped");
        assert!(!judge(&[400 * MB; 5]).0, "too few hours");
        assert!(judge(&[1750 * MB, 50 * MB, 50 * MB, 50 * MB, 50 * MB, 50 * MB]).0);
        assert!(
            !judge(&[1749 * MB, 50 * MB, 50 * MB, 50 * MB, 50 * MB, 50 * MB]).0,
            "too little"
        );
        assert!(!judge(&[1750 * MB, 49 * MB, 50 * MB, 50 * MB, 50 * MB, 60 * MB]).0);
        let mut burst = [49 * MB; 24];
        burst[0] = 30 * GB;
        assert!(!judge(&burst).0, "one burst, such as an update");
    }
}
