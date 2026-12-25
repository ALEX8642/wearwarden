//! Throwaway: rewrites a 20 MB file via temp-and-rename, 150 times, 2 s apart.
use std::{env, fs, io::Write, path::PathBuf, thread, time::{Duration, Instant}};

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(env::args().nth(1).expect("usage: rewriter <dir>"));
    fs::create_dir_all(&dir)?;
    let chunk = vec![7u8; 1_000_000];
    println!("pid {}", std::process::id());
    for i in 0..150 {
        let start = Instant::now();
        let tmp = dir.join("index.tmp");
        let mut f = fs::File::create(&tmp)?;
        for _ in 0..20 {
            f.write_all(&chunk)?;
        }
        drop(f);
        // A scanner can briefly hold the target open; retry rather than die.
        let target = dir.join("index.json");
        let mut tries = 0;
        while let Err(e) = fs::rename(&tmp, &target) {
            tries += 1;
            if tries > 20 { return Err(e); }
            thread::sleep(Duration::from_millis(50));
        }
        if i % 30 == 29 { println!("{} rewrites", i + 1); }
        thread::sleep(Duration::from_secs(2).saturating_sub(start.elapsed()));
    }
    Ok(())
}
