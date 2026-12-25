/// Lifetime bytes written, from an NVMe SMART health log page.
pub fn nvme_bytes_written(log: &[u8]) -> Option<u64> {
    // "Data Units Written": 16 bytes at offset 48, each unit 1000 sectors of 512 bytes.
    let units = u64::from_le_bytes(log.get(48..56)?.try_into().ok()?);
    (units > 0).then(|| units.saturating_mul(512_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_data_units_written_from_an_nvme_health_log() {
        let mut log = [0u8; 512];
        log[48..56].copy_from_slice(&1000u64.to_le_bytes());
        assert_eq!(nvme_bytes_written(&log), Some(512_000_000));
    }
    #[test]
    fn a_short_or_empty_log_gives_nothing() {
        assert_eq!(nvme_bytes_written(&[0; 40]), None);
        assert_eq!(nvme_bytes_written(&[0; 512]), None);
    }
}
