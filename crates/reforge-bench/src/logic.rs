//! Pure decisions of the benchmark. No Windows calls, so it is tested on any host.

/// Shortest horizontal run of marker pixels that counts. A 16 px icon can never reach it, a large
/// thumbnail of a generated picture always does.
pub const MARKER_RUN: usize = 30;

/// The generated test pictures carry a block of pure magenta, a colour neither Explorer draws
/// itself. The tolerance covers JPEG, video coding and scaling. `p` is 0x00RRGGBB.
pub fn is_marker(p: u32) -> bool {
    let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
    r > 200 && b > 200 && g < 70
}

/// Rows a marker block must be high before it counts as a thumbnail.
pub const MARKER_ROWS: u32 = 8;

/// Counts the marker blocks of a picture, fed one row at a time: each thumbnail of a generated
/// picture is one block, so this is the number of thumbnails on screen.
#[derive(Default)]
pub struct Blocks {
    /// Runs of the previous row as (start, end, rows so far).
    open: Vec<(usize, usize, u32)>,
    next: Vec<(usize, usize, u32)>,
    count: u32,
}

impl Blocks {
    pub fn row(&mut self, row: &[u32]) {
        self.next.clear();
        let mut start = 0;
        for x in 0..=row.len() {
            if x < row.len() && is_marker(row[x]) {
                continue;
            }
            if x - start >= MARKER_RUN {
                let above = self
                    .open
                    .iter()
                    .find(|(a, b, _)| *a < x && start < *b)
                    .map_or(0, |r| r.2);
                if above + 1 == MARKER_ROWS {
                    self.count += 1;
                }
                self.next.push((start, x, above + 1));
            }
            start = x + 1;
        }
        std::mem::swap(&mut self.open, &mut self.next);
    }

    pub fn count(&self) -> u32 {
        self.count
    }
}

/// Small deterministic random numbers (xorshift), so the test pictures can be made again.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    pub fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 16) % u64::from(n.max(1))) as u32
    }
}

fn fill(px: &mut [u8], w: usize, rect: (usize, usize, usize, usize), bgr: [u8; 3]) {
    let (x0, y0, x1, y1) = rect;
    for y in y0..y1 {
        for x in x0..x1 {
            px[(y * w + x) * 3..][..3].copy_from_slice(&bgr);
        }
    }
}

/// A unique picture as 24 bit BGR rows: a noisy background, random rectangles and discs, and the
/// magenta block in the middle (70 percent wide, 50 percent high).
pub fn picture(seed: u64, w: usize, h: usize) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut px = vec![0u8; w * h * 3];
    // Dark, green-ish colours only, so nothing outside the block can be mistaken for the marker.
    let base = [
        rng.below(90) as u8,
        80 + rng.below(100) as u8,
        rng.below(90) as u8,
    ];
    for (i, p) in px.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let n = ((i * 31 + i / w.max(1) * 17) % 23) as u8;
        *p = [base[0] + n, base[1] + n, base[2] + n];
    }
    for _ in 0..40 {
        let color = [
            rng.below(120) as u8,
            80 + rng.below(175) as u8,
            rng.below(120) as u8,
        ];
        let rw = 1 + rng.below((w / 4) as u32) as usize;
        let rh = 1 + rng.below((h / 4) as u32) as usize;
        let x = rng.below((w.saturating_sub(rw)) as u32) as usize;
        let y = rng.below((h.saturating_sub(rh)) as u32) as usize;
        if rng.below(2) == 0 {
            fill(&mut px, w, (x, y, x + rw, y + rh), color);
        } else {
            let r = rw.min(rh) / 2;
            let (cx, cy) = (x + r, y + r);
            for yy in cy.saturating_sub(r)..(cy + r).min(h) {
                let d = yy.abs_diff(cy);
                let half = ((r * r).saturating_sub(d * d) as f64).sqrt() as usize;
                fill(
                    &mut px,
                    w,
                    (cx.saturating_sub(half), yy, (cx + half).min(w), yy + 1),
                    color,
                );
            }
        }
    }
    let (bw, bh) = (w * 7 / 10, h / 2);
    let (x0, y0) = ((w - bw) / 2, (h - bh) / 2);
    fill(&mut px, w, (x0, y0, x0 + bw, y0 + bh), [255, 0, 255]);
    px
}

/// Last part of a Windows path.
pub fn leaf(path: &str) -> &str {
    let p = path.trim_end_matches('\\');
    p.rsplit('\\').next().unwrap_or(p)
}

/// Does a window title name this folder? Both programs start the title with the folder name,
/// followed by nothing or by a space ("name - Explorer").
pub fn title_names(title: &str, folder: &str) -> bool {
    let (t, f) = (title.to_lowercase(), folder.to_lowercase());
    t.strip_prefix(&f)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

/// The only rule under which the harness may end a process: the shell was positively identified
/// (it owns "Progman" or "Shell_TrayWnd") and this is not it. Unknown shell means never.
pub fn may_terminate(pid: u32, shell_pids: &[u32]) -> bool {
    pid != 0 && !shell_pids.is_empty() && !shell_pids.contains(&pid)
}

/// One navigation of the `nav` test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    TypeSmall,
    TypeBig,
    Back,
    Forward,
}

/// Start folder, type the small folder, type the big one, then Back and Forward twice.
pub const NAV_STEPS: [Step; 6] = [
    Step::TypeSmall,
    Step::TypeBig,
    Step::Back,
    Step::Forward,
    Step::Back,
    Step::Forward,
];

/// Seconds added to "now" for the copies of one run, unique for every run, program and file.
pub fn time_offset(run: usize, program: usize, file: usize) -> u64 {
    (run as u64) * 100_000 + (program as u64) * 10_000 + file as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_counted_once_each() {
        let magenta = 0x00ff_00ff;
        let empty = vec![0u32; 200];
        let mut two = empty.clone();
        two[10..50].fill(magenta);
        two[100..160].fill(magenta);
        let mut short = empty.clone();
        short[10..10 + MARKER_RUN - 1].fill(magenta);
        let mut b = Blocks::default();
        for _ in 0..20 {
            b.row(&two);
        }
        assert_eq!(b.count(), 2);
        b.row(&empty);
        for _ in 0..MARKER_ROWS - 1 {
            b.row(&two);
        }
        assert_eq!(b.count(), 2, "too low to count");
        for _ in 0..20 {
            b.row(&short);
        }
        assert_eq!(b.count(), 2, "too narrow to count");
        assert!(is_marker(0x00e0_20e8));
        assert!(!is_marker(0x0000_78d4));
        assert!(!is_marker(0x00ff_ffff));
    }

    #[test]
    fn pictures_are_unique_and_repeatable_and_marked() {
        let (w, h) = (160, 120);
        let a = picture(1, w, h);
        assert_eq!(a, picture(1, w, h));
        assert_ne!(a, picture(2, w, h));
        assert_eq!(a.len(), w * h * 3);
        let mut blocks = Blocks::default();
        for r in a.as_chunks::<3>().0.chunks(w) {
            let px: Vec<u32> = r
                .iter()
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
                .collect();
            blocks.row(&px);
        }
        assert_eq!(blocks.count(), 1);
    }

    #[test]
    fn leaf_of_paths() {
        assert_eq!(leaf(r"C:\a\b"), "b");
        assert_eq!(leaf(r"C:\a\b\"), "b");
        assert_eq!(leaf(r"X:\.Development"), ".Development");
        assert_eq!(leaf("plain"), "plain");
    }

    #[test]
    fn titles_name_their_folder() {
        assert!(title_names("big10k - Reforge Explorer", "big10k"));
        assert!(title_names("big10k", "big10k"));
        assert!(title_names("Big10k und 1 weitere Registerkarte", "big10k"));
        assert!(!title_names("big100k - Explorer", "big10k"));
        assert!(!title_names("navroot - Explorer", "big10k"));
    }

    #[test]
    fn the_shell_is_never_terminated() {
        assert!(may_terminate(10, &[4]));
        assert!(!may_terminate(4, &[4, 7]));
        assert!(!may_terminate(7, &[4, 7]));
        assert!(!may_terminate(10, &[]));
        assert!(!may_terminate(0, &[4]));
    }

    #[test]
    fn time_offsets_do_not_collide() {
        assert_ne!(time_offset(1, 0, 5), time_offset(1, 1, 5));
        assert_ne!(time_offset(1, 0, 5), time_offset(2, 0, 5));
        assert!(time_offset(1, 0, 9999) < time_offset(1, 1, 0));
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("logic.rs").contains('\u{2014}'));
    }
}
