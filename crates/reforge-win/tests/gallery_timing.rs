//! How long the Gallery takes to list and how many picture sizes it knows. Reads only.
//! Run on the reference PC: `gallery_timing-*.exe --ignored --nocapture`.
#![cfg(windows)]

use std::sync::atomic::AtomicBool;

#[test]
#[ignore = "measures the real picture folders of the PC it runs on"]
fn gallery_listing_time() {
    let cancel = AtomicBool::new(false);
    for run in 1..=3 {
        let start = std::time::Instant::now();
        let listing = reforge_win::namespace::enumerate("shell:Gallery", &cancel).expect("gallery");
        let total = start.elapsed().as_secs_f64() * 1000.0;
        let known = listing.items.iter().filter(|i| i.pixels.0 > 0).count();
        println!(
            "run {run}: {} items in {total:.0} ms, {known} sizes known",
            listing.items.len()
        );
    }
}
