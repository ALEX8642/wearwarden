const GB: u64 = 1_000_000_000;
const HISTORY_DAYS: usize = 7;
const MULTIPLE: u64 = 5;
const FLOOR: u64 = GB;
const DAILY_CAP: u64 = 50 * GB;

/// What other users see for the same app.
#[derive(Debug, Clone, Copy)]
pub struct Community {
    pub busy_day: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    AboveOwnNormal,
    AboveCommunity,
    DailyCap,
}

/// Whether today's writes deserve a look. `history` holds only days the service ran.
/// Community numbers can only add a reason, never remove one.
pub fn judge(today: u64, history: &[u64], community: Option<&Community>, excluded: bool) -> Option<Reason> {
    if excluded {
        return None;
    }
    if today > DAILY_CAP {
        return Some(Reason::DailyCap);
    }
    if today <= FLOOR {
        return None;
    }
    if history.len() >= HISTORY_DAYS && today > median(history).saturating_mul(MULTIPLE) {
        return Some(Reason::AboveOwnNormal);
    }
    let above_others = community.is_some_and(|c| today > c.busy_day.saturating_mul(MULTIPLE));
    above_others.then_some(Reason::AboveCommunity)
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
        assert_eq!(judge(2 * GB, &[GB / 10; 6], None, false), None);
        assert_eq!(
            judge(2 * GB, &[GB / 10; 7], None, false),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn typical_is_the_median_not_the_mean() {
        let mut history = [GB / 10; 7];
        history[0] = 100 * GB;
        assert_eq!(judge(2 * GB, &history, None, false), Some(Reason::AboveOwnNormal));
    }
    #[test]
    fn small_writes_never_alert() {
        assert_eq!(judge(GB / 2, &[1; 30], None, false), None);
    }
    #[test]
    fn community_applies_without_history() {
        let c = Community { busy_day: GB / 10 };
        assert_eq!(judge(2 * GB, &[], Some(&c), false), Some(Reason::AboveCommunity));
    }
    #[test]
    fn daily_cap() {
        assert_eq!(judge(51 * GB, &[], None, false), Some(Reason::DailyCap));
    }
    #[test]
    fn community_cannot_silence() {
        let c = Community { busy_day: 100 * GB };
        assert_eq!(
            judge(2 * GB, &[GB / 10; 7], Some(&c), false),
            Some(Reason::AboveOwnNormal)
        );
    }
    #[test]
    fn excluded_app_has_no_volume_alert() {
        assert_eq!(judge(80 * GB, &[], None, true), None);
    }
}
