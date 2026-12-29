//! Numbers from a series of window captures. No Windows calls, so it is tested on any host.

/// One capture of a window: when it was taken (ms since the process was started), a hash of all
/// pixels, and a coarse signature (block sums) to compare frames that differ in a few pixels.
#[derive(Clone, Debug)]
pub struct Frame {
    pub t_ms: f64,
    pub hash: u64,
    /// Hash of the body below the top 135 px chrome strip (file list, nav pane, status bar).
    pub body_hash: u64,
    /// Blocks of the test pictures' marker colour in the body: the thumbnails on screen.
    pub marker: u32,
    pub sig: Vec<u32>,
}

/// Spread of repeated measurements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub n: usize,
    pub min: f64,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
}

/// Minimum, median, 95th percentile (nearest rank) and maximum. None for an empty list.
pub fn summarize(values: &[f64]) -> Option<Summary> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    let median = if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    };
    let rank = ((0.95 * n as f64).ceil() as usize).clamp(1, n);
    Some(Summary {
        n,
        min: v[0],
        median,
        p95: v[rank - 1],
        max: v[n - 1],
    })
}

/// How different two signatures are: 0 for identical, 1 for completely different.
pub fn sig_distance(a: &[u32], b: &[u32]) -> f64 {
    let mut diff = 0u64;
    let mut total = 0u64;
    for (x, y) in a.iter().zip(b) {
        diff += x.abs_diff(*y) as u64;
        total += *x as u64 + *y as u64;
    }
    if total == 0 {
        0.0
    } else {
        diff as f64 / total as f64
    }
}

/// Bounding box (left, top, right, bottom in pixels of a `width` x `height` picture) of the grid
/// cells whose block sums differ between two signatures. None when they are identical.
pub fn changed_box(
    a: &[u32],
    b: &[u32],
    cols: usize,
    width: i32,
    height: i32,
) -> Option<(i32, i32, i32, i32)> {
    let rows = a.len() / cols.max(1);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    let mut any = false;
    for (i, (p, q)) in a.iter().zip(b).enumerate() {
        if p != q {
            any = true;
            let (cx, cy) = (i % cols, i / cols);
            x0 = x0.min(cx);
            y0 = y0.min(cy);
            x1 = x1.max(cx + 1);
            y1 = y1.max(cy + 1);
        }
    }
    any.then(|| {
        (
            (x0 as i32 * width) / cols as i32,
            (y0 as i32 * height) / rows as i32,
            (x1 as i32 * width) / cols as i32,
            (y1 as i32 * height) / rows as i32,
        )
    })
}

/// Index of the first frame of the trailing run of frames whose `body_hash` matches the last frame.
pub fn body_stable_from(frames: &[Frame]) -> Option<usize> {
    let last = frames.last()?;
    let mut i = frames.len() - 1;
    while i > 0 && frames[i - 1].body_hash == last.body_hash {
        i -= 1;
    }
    Some(i)
}

/// Index of the first frame of the trailing run of frames identical to the last frame.
pub fn stable_from(frames: &[Frame]) -> Option<usize> {
    let last = frames.last()?;
    let mut i = frames.len() - 1;
    while i > 0 && frames[i - 1].hash == last.hash {
        i -= 1;
    }
    Some(i)
}

/// Like `stable_from`, but frames within `tolerance` of the last one count as equal (a blinking
/// caret or a one-pixel animation does not keep the window from being "done").
pub fn stable_from_tol(frames: &[Frame], tolerance: f64) -> Option<usize> {
    let last = frames.last()?;
    let mut i = frames.len() - 1;
    while i > 0 && sig_distance(&frames[i - 1].sig, &last.sig) <= tolerance {
        i -= 1;
    }
    Some(i)
}

/// Index of the first frame that differs from the first one.
pub fn first_change(frames: &[Frame]) -> Option<usize> {
    let first = frames.first()?;
    frames.iter().position(|f| f.hash != first.hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: f64, hash: u64, cell: u32) -> Frame {
        Frame {
            t_ms: t,
            hash,
            body_hash: hash,
            marker: 0,
            sig: vec![cell, 100],
        }
    }

    #[test]
    fn summary_of_odd_and_even_lists() {
        let s = summarize(&[5.0, 1.0, 3.0]).unwrap();
        assert_eq!((s.min, s.median, s.max), (1.0, 3.0, 5.0));
        let s = summarize(&[4.0, 1.0, 3.0, 2.0]).unwrap();
        assert_eq!(s.median, 2.5);
        assert_eq!(s.n, 4);
        assert!(summarize(&[]).is_none());
    }

    #[test]
    fn p95_is_the_nearest_rank() {
        let v: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(summarize(&v).unwrap().p95, 19.0);
        assert_eq!(summarize(&[7.0]).unwrap().p95, 7.0);
        assert_eq!(summarize(&[1.0, 9.0]).unwrap().p95, 9.0);
    }

    #[test]
    fn stable_run_is_found_from_the_back() {
        let f = [
            frame(1.0, 1, 10),
            frame(2.0, 2, 20),
            frame(3.0, 3, 30),
            frame(4.0, 3, 30),
            frame(5.0, 3, 30),
        ];
        assert_eq!(stable_from(&f), Some(2));
        assert_eq!(stable_from(&f[..1]), Some(0));
        assert_eq!(stable_from(&[]), None);
    }

    #[test]
    fn a_flicker_in_the_middle_does_not_count_as_stable() {
        let f = [
            frame(1.0, 3, 30),
            frame(2.0, 9, 31),
            frame(3.0, 3, 30),
            frame(4.0, 3, 30),
        ];
        assert_eq!(stable_from(&f), Some(2));
    }

    #[test]
    fn tolerance_skips_tiny_differences() {
        let f = [
            frame(1.0, 1, 1000),
            frame(2.0, 2, 3000),
            frame(3.0, 3, 3001),
            frame(4.0, 4, 3000),
        ];
        assert_eq!(stable_from(&f), Some(3));
        assert_eq!(stable_from_tol(&f, 0.001), Some(1));
        assert!(sig_distance(&[0, 0], &[0, 0]) == 0.0);
        assert!(sig_distance(&[10, 0], &[0, 10]) > 0.99);
    }

    #[test]
    fn first_change_finds_the_first_different_picture() {
        let f = [frame(1.0, 5, 1), frame(2.0, 5, 1), frame(3.0, 6, 2)];
        assert_eq!(first_change(&f), Some(2));
        assert_eq!(first_change(&f[..2]), None);
    }

    #[test]
    fn changed_box_covers_the_differing_cells() {
        // a 4 x 2 grid over a 400 x 200 picture; cells (1,0) and (2,1) differ
        let a = [0, 5, 0, 0, 0, 0, 0, 0];
        let b = [0, 6, 0, 0, 0, 0, 7, 0];
        assert_eq!(changed_box(&a, &b, 4, 400, 200), Some((100, 0, 300, 200)));
        assert_eq!(changed_box(&a, &a, 4, 400, 200), None);
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("stats.rs").contains('\u{2014}'));
    }
}
