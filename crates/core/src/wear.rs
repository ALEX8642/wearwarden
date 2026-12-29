//! What an amount of writing means for a drive's life. An estimate, and always worded as one: ratings
//! differ, and what a program writes to files is not exactly what reaches the drive.

/// What a typical 1 TB drive is rated to take over its life.
const RATED: u64 = 600_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wear {
    Fine,
    WorthFixing,
    Urgent,
}

/// Percent of the rated life used in a year of days like this.
fn percent_a_year(a_day: u64) -> f64 {
    a_day as f64 * 365.0 * 100.0 / RATED as f64
}

pub fn wear(a_day: u64) -> Wear {
    match percent_a_year(a_day) {
        p if p < 1.0 => Wear::Fine,
        p if p <= 10.0 => Wear::WorthFixing,
        _ => Wear::Urgent,
    }
}

/// The share of the rated life used in a year, as a person would say it.
pub fn share_a_year(a_day: u64) -> String {
    match percent_a_year(a_day) {
        p if p < 0.1 => "under 0.1%".into(),
        p if p < 1.0 => format!("{:.1}%", p.min(0.9)), // 1% is the next level
        p if p < 100.0 => format!("{p:.0}%"),
        _ => "over 100%".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    #[test]
    fn the_levels_are_one_and_ten_percent_a_year() {
        assert_eq!(wear(0), Wear::Fine);
        assert_eq!(wear(16 * GB), Wear::Fine);
        assert_eq!(wear(17 * GB), Wear::WorthFixing);
        assert_eq!(wear(164 * GB), Wear::WorthFixing);
        assert_eq!(wear(165 * GB), Wear::Urgent);
        assert_eq!(wear(u64::MAX), Wear::Urgent);
    }
    #[test]
    fn shares_are_never_more_exact_than_the_estimate() {
        assert_eq!(share_a_year(GB), "under 0.1%");
        assert_eq!(share_a_year(11_500_000_000), "0.7%");
        assert_eq!(share_a_year(16_400_000_000), "0.9%", "still fine, so not 1%");
        assert_eq!(share_a_year(100 * GB), "6%");
        assert_eq!(share_a_year(240 * GB), "15%");
        assert_eq!(share_a_year(2_000 * GB), "over 100%");
    }
}
