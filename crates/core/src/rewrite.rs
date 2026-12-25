use std::collections::HashMap;

const MIN_WRITTEN: u64 = 100_000_000;
const RATIO: u64 = 20;

#[derive(Debug, Clone)]
pub enum FileEvent {
    Write {
        path: String,
        bytes: u64,
        end_offset: u64,
    },
    Rename {
        from: String,
        to: String,
    },
}

/// A file that was written many times over.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rewrite {
    pub path: String,
    pub written: u64,
    pub size: u64,
}

/// Files whose writes far exceed their size. A renamed temp file counts against its target.
pub fn find_rewrites(events: &[FileEvent]) -> Vec<Rewrite> {
    let mut files: HashMap<&str, (u64, u64)> = HashMap::new(); // written, largest end offset
    for event in events {
        match event {
            FileEvent::Write {
                path,
                bytes,
                end_offset,
            } => {
                let f = files.entry(path).or_default();
                f.0 = f.0.saturating_add(*bytes);
                f.1 = f.1.max(*end_offset);
            }
            FileEvent::Rename { from, to } => {
                if let Some((written, size)) = files.remove(from.as_str()) {
                    let f = files.entry(to).or_default();
                    f.0 = f.0.saturating_add(written);
                    f.1 = f.1.max(size);
                }
            }
        }
    }
    let mut found: Vec<Rewrite> = files
        .into_iter()
        .map(|(path, (written, size))| Rewrite {
            path: path.into(),
            written,
            size: size.max(1),
        })
        .filter(|r| r.written >= MIN_WRITTEN && r.written > r.size.saturating_mul(RATIO))
        .collect();
    found.sort_by(|a, b| b.written.cmp(&a.written).then_with(|| a.path.cmp(&b.path)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;
    fn w(path: &str, bytes: u64, end_offset: u64) -> FileEvent {
        FileEvent::Write {
            path: path.into(),
            bytes,
            end_offset,
        }
    }
    fn mv(from: &str, to: &str) -> FileEvent {
        FileEvent::Rename {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn temp_and_rename_counts_against_target() {
        let ev: Vec<_> = (0..30)
            .flat_map(|_| [w("a.tmp", 20 * MB, 20 * MB), mv("a.tmp", "a.json")])
            .collect();
        let want = Rewrite {
            path: "a.json".into(),
            written: 600 * MB,
            size: 20 * MB,
        };
        assert_eq!(find_rewrites(&ev), vec![want]);
    }
    #[test]
    fn large_sequential_download_is_fine() {
        let ev: Vec<_> = (1..=100).map(|i| w("game.pak", 10 * MB, i * 10 * MB)).collect();
        assert!(find_rewrites(&ev).is_empty());
    }
    #[test]
    fn under_100_mb_is_ignored() {
        let ev: Vec<_> = (0..99).map(|_| w("small", MB, MB)).collect();
        assert!(find_rewrites(&ev).is_empty());
    }
    #[test]
    fn zero_size_does_not_panic() {
        assert_eq!(find_rewrites(&[w("x", 200 * MB, 0)])[0].size, 1);
    }
}
