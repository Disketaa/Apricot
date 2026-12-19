// Live diagnostic: starts a real project display and polls the demand-driven
// latest/stats channel at 1 Hz, printing per-probe latency. Run manually:
//   cargo test --manifest-path src-tauri/Cargo.toml --lib -- live_display_channel_probe --ignored -- --nocapture
#[cfg(test)]
mod live_probe_tests {
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "live diagnostic: requires a running WSA device, run with --ignored"]
    fn live_display_channel_probe() {
        let adb = crate::commands::adb_connection::adb_path().expect("adb path");
        let display = crate::commands::meitu_display::AndroidDisplay::start_project(&adb, 0)
            .expect("start project display");
        eprintln!("[probe] display={} started", display.id);
        let mut last_sequence = 0u64;
        for round in 0..20 {
            let started = Instant::now();
            let probe = display.try_latest_frame(last_sequence);
            match probe {
                Some(Ok(Some((w, h, rgba, sequence, _)))) => {
                    last_sequence = sequence;
                    eprintln!(
                        "[probe] r={round} FRAME seq={sequence} {w}x{} bytes={} in {:?}",
                        h,
                        rgba.len(),
                        started.elapsed()
                    );
                }
                Some(Ok(None)) => {
                    eprintln!(
                        "[probe] r={round} empty/unchanged in {:?}",
                        started.elapsed()
                    );
                }
                Some(Err(error)) => {
                    eprintln!(
                        "[probe] r={round} ERROR {:?} after {:?}",
                        error,
                        started.elapsed()
                    );
                }
                None => {
                    eprintln!(
                        "[probe] r={round} channel busy after {:?}",
                        started.elapsed()
                    );
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let counters = display.project_counters();
        eprintln!("[probe] counters {counters:?}");
    }
}
