//! Portable playlist (with shuffle), playback state, full-client overlay layout geometry,
//! hit testing, German formatters, and settings for Reforge Video Player.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
};

use reforge_kit::{color::DirtyRect, settings::WindowRect};
use reforge_win::media_player::{MediaInfo, is_playable_video_ext};
use serde::{Deserialize, Serialize};

pub use crate::theme::PlayerTheme;

pub const PLAYBACK_SPEEDS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
pub const DEFAULT_VOLUME: f32 = 0.8;
pub const SKIP_BACK_100NS: i64 = 10 * 10_000_000;
pub const SKIP_FWD_100NS: i64 = 30 * 10_000_000;

/// Persisted player preferences (`%LOCALAPPDATA%\Reforge\player.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    pub window: Option<WindowRect>,
    pub volume: f32,
    pub muted: bool,
    pub loop_enabled: bool,
    pub shuffle_enabled: bool,
    pub subtitles_enabled: bool,
    pub show_info: bool,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            window: None,
            volume: DEFAULT_VOLUME,
            muted: false,
            loop_enabled: false,
            shuffle_enabled: false,
            subtitles_enabled: true,
            show_info: false,
        }
    }
}

/// Find the index in `PLAYBACK_SPEEDS` closest to `speed`.
pub fn speed_index(speed: f32) -> usize {
    if !speed.is_finite() {
        return 3; // 1.0x
    }
    let mut best_idx = 3;
    let mut best_diff = f32::MAX;
    for (i, &cand) in PLAYBACK_SPEEDS.iter().enumerate() {
        let diff = (cand - speed).abs();
        if diff < best_diff {
            best_diff = diff;
            best_idx = i;
        }
    }
    best_idx
}

/// Cycle to the next playback speed in `PLAYBACK_SPEEDS`.
pub fn next_speed(current: f32) -> f32 {
    let idx = speed_index(current);
    PLAYBACK_SPEEDS[(idx + 1) % PLAYBACK_SPEEDS.len()]
}

/// Return the display title matching stock Windows 11 Media Player (filename stem without ext).
pub fn media_title_stem(file_name: &str) -> String {
    let trimmed = file_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    Path::new(base)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| base.to_string())
}

/// Natural filename comparison matching case-insensitive text and integer runs.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_digits = &ab[a_start..i];
            let b_digits = &bb[b_start..j];
            let a_trim = trim_leading_zeros(a_digits);
            let b_trim = trim_leading_zeros(b_digits);
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim));
            if ord != Ordering::Equal {
                return ord;
            }
            let zero_ord = a_digits.len().cmp(&b_digits.len());
            if zero_ord != Ordering::Equal {
                return zero_ord;
            }
        } else {
            let ca = a[i..].chars().next().unwrap();
            let cb = b[j..].chars().next().unwrap();
            let ord = cmp_chars_ci(ca, cb);
            if ord != Ordering::Equal {
                return ord;
            }
            i += ca.len_utf8();
            j += cb.len_utf8();
        }
    }

    ab.len().cmp(&bb.len())
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_nz = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[first_nz..]
}

fn cmp_chars_ci(a: char, b: char) -> Ordering {
    let mut la = a.to_lowercase();
    let mut lb = b.to_lowercase();
    loop {
        match (la.next(), lb.next()) {
            (Some(ca), Some(cb)) => {
                let ord = ca.cmp(&cb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

fn file_name_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.rsplit(['/', '\\'])
        .next()
        .unwrap_or(s.as_ref())
        .to_string()
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Generate a deterministic shuffled permutation keeping `current` at slot 0.
fn build_shuffle_order(len: usize, current: usize, seed: u64) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let mut rest: Vec<usize> = (0..len).filter(|&i| i != current).collect();
    let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
    for i in (1..rest.len()).rev() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let j = (state >> 33) as usize % (i + 1);
        rest.swap(i, j);
    }
    let mut order = Vec::with_capacity(len);
    order.push(current.min(len - 1));
    order.extend(rest);
    order
}

/// Naturally sorted list of sibling playable video files with optional shuffle permutation.
#[derive(Clone, Debug, Default)]
pub struct VideoPlaylist {
    pub items: Vec<PathBuf>,
    pub index: usize,
    pub shuffle_order: Vec<usize>,
    pub shuffle_pos: usize,
}

impl VideoPlaylist {
    pub fn from_paths(mut paths: Vec<PathBuf>, current: Option<&Path>) -> Self {
        paths.sort_by(|a, b| natural_cmp(&file_name_key(a), &file_name_key(b)));
        let index = current
            .and_then(|c| paths.iter().position(|p| paths_match(p, c)))
            .unwrap_or(0);
        Self {
            items: paths,
            index,
            shuffle_order: Vec::new(),
            shuffle_pos: 0,
        }
    }

    pub fn from_directory(dir: &Path, current: Option<&Path>) -> Self {
        let mut paths = Vec::new();
        if let Ok(read_dir) = std::fs::read_dir(dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_video = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_playable_video_ext);
                if is_video {
                    paths.push(path);
                }
            }
        }
        Self::from_paths(paths, current)
    }

    pub fn from_target(target: &Path) -> Self {
        if target.is_dir() {
            Self::from_directory(target, None)
        } else {
            let absolute;
            let target = if target.parent() == Some(Path::new(""))
                && let Ok(path) = std::path::absolute(target)
            {
                absolute = path;
                &absolute
            } else {
                target
            };
            let parent = target.parent().filter(|p| !p.as_os_str().is_empty());
            let mut list = match parent {
                Some(dir) => Self::from_directory(dir, Some(target)),
                None => Self::default(),
            };
            if list.is_empty() && target.is_file() {
                list.items.push(target.to_path_buf());
                list.index = 0;
            } else if !list.select_path(target) && target.is_file() {
                list.items.push(target.to_path_buf());
                list.items
                    .sort_by(|a, b| natural_cmp(&file_name_key(a), &file_name_key(b)));
                list.select_path(target);
            }
            list
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn current(&self) -> Option<&Path> {
        self.items.get(self.index).map(PathBuf::as_path)
    }

    pub fn rebuild_shuffle(&mut self, seed: u64) {
        self.shuffle_order = build_shuffle_order(self.items.len(), self.index, seed);
        self.shuffle_pos = 0;
    }

    pub fn clear_shuffle(&mut self) {
        self.shuffle_order.clear();
        self.shuffle_pos = 0;
    }

    pub fn next(&mut self) -> Option<&Path> {
        if self.items.len() <= 1 {
            return None;
        }
        if self.shuffle_order.len() == self.items.len() {
            self.shuffle_pos = (self.shuffle_pos + 1) % self.shuffle_order.len();
            self.index = self.shuffle_order[self.shuffle_pos];
        } else {
            self.index = (self.index + 1) % self.items.len();
        }
        self.current()
    }

    pub fn prev(&mut self) -> Option<&Path> {
        if self.items.len() <= 1 {
            return None;
        }
        if self.shuffle_order.len() == self.items.len() {
            let n = self.shuffle_order.len();
            self.shuffle_pos = (self.shuffle_pos + n - 1) % n;
            self.index = self.shuffle_order[self.shuffle_pos];
        } else {
            self.index = (self.index + self.items.len() - 1) % self.items.len();
        }
        self.current()
    }

    pub fn select_path(&mut self, path: &Path) -> bool {
        if let Some(pos) = self.items.iter().position(|p| paths_match(p, path)) {
            self.index = pos;
            if let Some(sp) = self.shuffle_order.iter().position(|&idx| idx == pos) {
                self.shuffle_pos = sp;
            }
            true
        } else {
            false
        }
    }
}

/// Whether opening a video should begin playback immediately.
///
/// Interactive launches (`!is_diagnostic`) auto-play when a file is provided, matching stock
/// Windows 11 Media Player. Diagnostic modes (`--render`, `--selftest`, `--bench`) stay paused
/// unless `--playing` is explicitly requested so renders and checks remain deterministic.
pub fn should_autoplay_on_open(
    has_file: bool,
    is_diagnostic: bool,
    explicit_playing: bool,
) -> bool {
    has_file && (!is_diagnostic || explicit_playing)
}

/// Core mutable state of the video player.
#[derive(Clone, Debug)]
pub struct PlayerState {
    pub info: MediaInfo,
    pub playing: bool,
    pub pos_100ns: i64,
    pub volume: f32,
    pub muted: bool,
    pub speed: f32,
    pub loop_enabled: bool,
    pub shuffle_enabled: bool,
    pub subtitles_enabled: bool,
    pub has_subtitles: bool,
    pub show_info: bool,
    pub fullscreen: bool,
    pub mini_player: bool,
    pub chrome_visible: bool,
    pub volume_flyout_open: bool,
    pub seeking_drag: bool,
    pub volume_drag: bool,
    pub playlist: VideoPlaylist,
    pub file_size: u64,
    pub modified: u64,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self::from_settings(&PlayerSettings::default())
    }
}

impl PlayerState {
    pub fn from_settings(settings: &PlayerSettings) -> Self {
        let vol = if settings.volume.is_finite() {
            settings.volume.clamp(0.0, 1.0)
        } else {
            DEFAULT_VOLUME
        };
        Self {
            info: MediaInfo::default(),
            playing: false,
            pos_100ns: 0,
            volume: vol,
            muted: settings.muted,
            speed: 1.0,
            loop_enabled: settings.loop_enabled,
            shuffle_enabled: settings.shuffle_enabled,
            subtitles_enabled: settings.subtitles_enabled,
            has_subtitles: false,
            show_info: settings.show_info,
            fullscreen: false,
            mini_player: false,
            chrome_visible: true,
            volume_flyout_open: false,
            seeking_drag: false,
            volume_drag: false,
            playlist: VideoPlaylist::default(),
            file_size: 0,
            modified: 0,
        }
    }

    pub fn set_volume(&mut self, v: f32) {
        if v.is_finite() {
            self.volume = v.clamp(0.0, 1.0);
        }
    }

    pub fn step_volume(&mut self, delta: f32) {
        if delta.is_finite() {
            self.volume = (self.volume + delta).clamp(0.0, 1.0);
            if delta > 0.0 && self.muted {
                self.muted = false;
            }
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }

    pub fn set_speed(&mut self, speed: f32) {
        if speed.is_finite() && speed > 0.0 {
            self.speed = PLAYBACK_SPEEDS[speed_index(speed)];
        }
    }

    pub fn toggle_loop(&mut self) {
        self.loop_enabled = !self.loop_enabled;
    }

    pub fn toggle_shuffle(&mut self, seed: u64) {
        self.shuffle_enabled = !self.shuffle_enabled;
        if self.shuffle_enabled {
            self.playlist.rebuild_shuffle(seed);
        } else {
            self.playlist.clear_shuffle();
        }
    }

    pub fn toggle_subtitles(&mut self) {
        self.subtitles_enabled = !self.subtitles_enabled;
    }

    pub fn toggle_info(&mut self) {
        self.show_info = !self.show_info;
    }

    pub fn set_pos_clamped(&mut self, pos_100ns: i64) {
        let max_pos = self.info.duration_100ns.max(0);
        self.pos_100ns = if max_pos > 0 {
            pos_100ns.clamp(0, max_pos)
        } else {
            pos_100ns.max(0)
        };
    }

    pub fn seek_relative(&mut self, delta_100ns: i64) -> i64 {
        let next = self.pos_100ns.saturating_add(delta_100ns);
        self.set_pos_clamped(next);
        self.pos_100ns
    }

    pub fn progress_fraction(&self) -> f64 {
        if self.info.duration_100ns <= 0 {
            0.0
        } else {
            (self.pos_100ns.max(0) as f64 / self.info.duration_100ns as f64).clamp(0.0, 1.0)
        }
    }

    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    /// Keep chrome pinned visible when paused, flyout open, info pane open, or seeking.
    pub fn should_keep_chrome_visible(&self) -> bool {
        !self.playing || self.volume_flyout_open || self.show_info || self.seeking_drag
    }
}

/// Interactive controls matching stock Windows 11 Media Player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Home,
    SeekTrack,
    Shuffle,
    Prev,
    SkipBack10,
    PlayPause,
    SkipFwd30,
    Next,
    Repeat,
    Subtitles,
    Volume,
    VolumeFlyoutTrack,
    Fullscreen,
    MiniPlayer,
    More,
    InfoOpenLocation,
}

impl HitTarget {
    pub fn uia_id(self) -> i32 {
        match self {
            Self::Home => 10,
            Self::SeekTrack => 20,
            Self::Shuffle => 21,
            Self::Prev => 22,
            Self::SkipBack10 => 23,
            Self::PlayPause => 24,
            Self::SkipFwd30 => 25,
            Self::Next => 26,
            Self::Repeat => 27,
            Self::Subtitles => 28,
            Self::Volume => 29,
            Self::VolumeFlyoutTrack => 30,
            Self::Fullscreen => 31,
            Self::MiniPlayer => 32,
            Self::More => 33,
            Self::InfoOpenLocation => 40,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Wiedergabeliste",
            Self::SeekTrack => "Wiedergabeposition",
            Self::Shuffle => "Zufallswiedergabe",
            Self::Prev => "Vorheriges Video",
            Self::SkipBack10 => "10 Sekunden zurück",
            Self::PlayPause => "Wiedergabe/Pause",
            Self::SkipFwd30 => "30 Sekunden vorwärts",
            Self::Next => "Nächstes Video",
            Self::Repeat => "Wiederholen",
            Self::Subtitles => "Untertitel",
            Self::Volume => "Lautstärke",
            Self::VolumeFlyoutTrack => "Lautstärkeregler",
            Self::Fullscreen => "Vollbild",
            Self::MiniPlayer => "Mini-Player",
            Self::More => "Weitere Optionen",
            Self::InfoOpenLocation => "Dateipfad öffnen",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Home => "Wiedergabeliste",
            Self::SeekTrack => "Zum Springen klicken oder ziehen",
            Self::Shuffle => "Zufallswiedergabe (S)",
            Self::Prev => "Vorheriges Video (Bild auf)",
            Self::SkipBack10 => "10 Sekunden zurück (Pfeil links / J)",
            Self::PlayPause => "Wiedergabe/Pause (Leertaste)",
            Self::SkipFwd30 => "30 Sekunden vorwärts (Pfeil rechts / L)",
            Self::Next => "Nächstes Video (Bild ab)",
            Self::Repeat => "Wiederholen",
            Self::Subtitles => "Untertitel und Audio (C)",
            Self::Volume => "Lautstärke (M = Stumm)",
            Self::VolumeFlyoutTrack => "Lautstärke anpassen",
            Self::Fullscreen => "Vollbild umschalten (F / F11)",
            Self::MiniPlayer => "Mini-Player umschalten (Strg+M)",
            Self::More => "Weitere Optionen",
            Self::InfoOpenLocation => "Ordner im Explorer öffnen",
        }
    }
}

#[inline]
pub fn rect_contains(r: DirtyRect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

/// Complete computed overlay geometry for one frame of Reforge Video Player.
#[derive(Clone, Debug)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub show_info: bool,
    pub fullscreen: bool,
    pub mini_player: bool,
    pub chrome_visible: bool,
    /// Full-client edge-to-edge video stage (minus optional right info pane).
    pub stage_rect: DirtyRect,
    pub top_bar: Option<DirtyRect>,
    pub bottom_bar: Option<DirtyRect>,
    pub info_rect: Option<DirtyRect>,
    pub seek_track: Option<DirtyRect>,
    pub volume_flyout: Option<(DirtyRect, DirtyRect)>,
    pub top_buttons: Vec<(HitTarget, DirtyRect)>,
    pub bottom_buttons: Vec<(HitTarget, DirtyRect)>,
    pub info_open_location: Option<DirtyRect>,
    pub title_origin: Option<(i32, i32, i32)>,
    pub subtitle_bottom_y: i32,
}

impl Layout {
    pub fn compute(
        width: i32,
        height: i32,
        show_info: bool,
        fullscreen: bool,
        mini_player: bool,
        chrome_visible: bool,
        volume_flyout_open: bool,
    ) -> Self {
        let w = width.max(1);
        let h = height.max(1);

        let show_pane = show_info && !fullscreen && !mini_player && w >= 600;
        let info_w = if show_pane {
            PlayerTheme::INFO_PANE_W
        } else {
            0
        };
        let stage_w = (w - info_w).max(1);
        // Edge-to-edge video stage spanning full window height!
        let stage_rect = (0, 0, stage_w, h);
        let info_rect = if show_pane {
            Some((stage_w, 0, w, h))
        } else {
            None
        };

        let show_top = chrome_visible && !fullscreen && !mini_player;
        let show_bottom = chrome_visible;

        let top_bar = show_top.then_some((0, 0, stage_w, PlayerTheme::TOP_BAR_H.min(h)));
        let bot_h = if mini_player {
            PlayerTheme::MINI_BOTTOM_BAR_H.min(h)
        } else {
            PlayerTheme::BOTTOM_BAR_H.min(h)
        };
        let bottom_bar = show_bottom.then_some((0, (h - bot_h).max(0), stage_w, h));

        let mut top_buttons = Vec::new();
        if let Some(tb) = top_bar {
            top_buttons.push((HitTarget::Home, (4, tb.1, 44, tb.3)));
        }

        let mut bottom_buttons = Vec::with_capacity(14);
        let mut seek_track = None;
        let mut volume_flyout = None;
        let mut title_origin = None;

        if let Some(bb) = bottom_bar {
            let bottom_y = bb.1;
            let bar_w = bb.2;

            if mini_player {
                let seek_cy = bottom_y + 12;
                let sx0 = 12.min(bar_w / 2);
                let sx1 = (bar_w - 12).max(sx0 + 16);
                seek_track = Some((
                    sx0,
                    seek_cy - PlayerTheme::TRACK_HIT_H / 2,
                    sx1,
                    seek_cy + PlayerTheme::TRACK_HIT_H / 2,
                ));
                let cy = bottom_y + 36;
                let btn = |cx: i32, size: i32| {
                    (cx - size / 2, cy - size / 2, cx + size / 2, cy + size / 2)
                };
                bottom_buttons.push((HitTarget::PlayPause, btn(bar_w / 2, 34)));
                bottom_buttons.push((HitTarget::SkipBack10, btn(bar_w / 2 - 44, 30)));
                bottom_buttons.push((HitTarget::SkipFwd30, btn(bar_w / 2 + 44, 30)));
                bottom_buttons.push((HitTarget::MiniPlayer, btn(bar_w - 24, 30)));
            } else {
                // Seekbar row matching stock dark-de-player.png (y = bottom_y + 16, x = 77..w-77).
                let seek_cy = bottom_y + PlayerTheme::SEEK_OFFSET_Y;
                let sx0 = PlayerTheme::SEEK_LEFT_PAD.min(bar_w / 2);
                let sx1 = (bar_w - PlayerTheme::SEEK_RIGHT_PAD).max(sx0 + 20);
                seek_track = Some((
                    sx0,
                    seek_cy - PlayerTheme::TRACK_HIT_H / 2,
                    sx1,
                    seek_cy + PlayerTheme::TRACK_HIT_H / 2,
                ));

                // Controls row matching stock dark-de-player.png (center y = bottom_y + 74).
                let cy = bottom_y + PlayerTheme::CONTROLS_OFFSET_Y;
                let half_btn = PlayerTheme::CTRL_BTN_W / 2;
                let btn = |cx: i32| (cx - half_btn, cy - half_btn, cx + half_btn, cy + half_btn);

                // Center cluster (exact stock offsets around bar_w / 2):
                // Shuffle (-139), Prev (-95), SkipBack10 (-51), PlayPause (0, 56px),
                // SkipFwd30 (+51), Next (+95), Repeat (+139).
                let center_x = bar_w / 2;
                let play_r = PlayerTheme::PLAY_DIAMETER / 2;
                let side = PlayerTheme::PLAY_SIDE_OFFSET;
                let step = PlayerTheme::CTRL_STEP;

                bottom_buttons.push((HitTarget::Shuffle, btn(center_x - side - step * 2)));
                bottom_buttons.push((HitTarget::Prev, btn(center_x - side - step)));
                bottom_buttons.push((HitTarget::SkipBack10, btn(center_x - side)));
                bottom_buttons.push((
                    HitTarget::PlayPause,
                    (
                        center_x - play_r,
                        cy - play_r,
                        center_x + play_r,
                        cy + play_r,
                    ),
                ));
                bottom_buttons.push((HitTarget::SkipFwd30, btn(center_x + side)));
                bottom_buttons.push((HitTarget::Next, btn(center_x + side + step)));
                bottom_buttons.push((HitTarget::Repeat, btn(center_x + side + step * 2)));

                // Right cluster (exact stock spacing: 44 px center-to-center from right edge).
                let more_cx = bar_w - 22;
                let mini_cx = more_cx - step;
                let full_cx = mini_cx - step;
                let vol_cx = full_cx - step;
                let sub_cx = vol_cx - step;

                if sub_cx - half_btn > center_x + side + step * 2 + half_btn + 8 {
                    bottom_buttons.push((HitTarget::Subtitles, btn(sub_cx)));
                    bottom_buttons.push((HitTarget::Volume, btn(vol_cx)));
                    bottom_buttons.push((HitTarget::Fullscreen, btn(full_cx)));
                    bottom_buttons.push((HitTarget::MiniPlayer, btn(mini_cx)));
                }
                bottom_buttons.push((HitTarget::More, btn(more_cx)));

                // Left media title (filename stem without extension).
                let left_max = (center_x - side - step * 2 - half_btn - 24).max(40);
                title_origin = Some((15, cy - 15, left_max));

                // Inline translucent volume slider flyout above the Volume button.
                if volume_flyout_open
                    && let Some((_, vr)) =
                        bottom_buttons.iter().find(|(t, _)| *t == HitTarget::Volume)
                {
                    let vcx = (vr.0 + vr.2) / 2;
                    let fw = PlayerTheme::VOL_FLYOUT_W;
                    let fh = PlayerTheme::VOL_FLYOUT_H;
                    let fx0 = (vcx - fw / 2).clamp(8, (bar_w - fw - 8).max(8));
                    let fy1 = (bottom_y - 8).max(fh + 8);
                    let fy0 = fy1 - fh;
                    let card = (fx0, fy0, fx0 + fw, fy1);
                    let track_cy = fy0 + fh / 2;
                    let track = (
                        fx0 + 18,
                        track_cy - PlayerTheme::TRACK_HIT_H / 2,
                        fx0 + fw - 18,
                        track_cy + PlayerTheme::TRACK_HIT_H / 2,
                    );
                    volume_flyout = Some((card, track));
                }
            }
        }

        let info_open_location = info_rect.map(|ir| {
            let x0 = ir.0 + 16;
            let x1 = ir.2 - 16;
            let y1 = ir.3 - 18;
            let y0 = (y1 - 32).max(ir.1 + 12);
            (x0, y0, x1, y1)
        });

        let subtitle_bottom_y = match bottom_bar {
            Some(bb) => (bb.1 - 24).max(48),
            None => (h - 28).max(48),
        };

        Self {
            width: w,
            height: h,
            show_info: show_pane,
            fullscreen,
            mini_player,
            chrome_visible,
            stage_rect,
            top_bar,
            bottom_bar,
            info_rect,
            seek_track,
            volume_flyout,
            top_buttons,
            bottom_buttons,
            info_open_location,
            title_origin,
            subtitle_bottom_y,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        if let Some((card, track)) = self.volume_flyout
            && rect_contains(card, x, y)
        {
            if rect_contains(track, x, y) {
                return Some((HitTarget::VolumeFlyoutTrack, track));
            }
            return Some((HitTarget::Volume, card));
        }
        for &(target, r) in &self.top_buttons {
            if rect_contains(r, x, y) {
                return Some((target, r));
            }
        }
        if let Some(st) = self.seek_track
            && rect_contains(st, x, y)
        {
            return Some((HitTarget::SeekTrack, st));
        }
        for &(target, r) in &self.bottom_buttons {
            if rect_contains(r, x, y) {
                return Some((target, r));
            }
        }
        if let Some(r) = self.info_open_location
            && rect_contains(r, x, y)
        {
            return Some((HitTarget::InfoOpenLocation, r));
        }
        None
    }

    pub fn is_over_chrome(&self, x: i32, y: i32) -> bool {
        self.top_bar.is_some_and(|r| rect_contains(r, x, y))
            || self.bottom_bar.is_some_and(|r| rect_contains(r, x, y))
            || self
                .volume_flyout
                .is_some_and(|(c, _)| rect_contains(c, x, y))
    }

    pub fn rect_of(&self, target: HitTarget) -> Option<DirtyRect> {
        match target {
            HitTarget::SeekTrack => self.seek_track,
            HitTarget::VolumeFlyoutTrack => self.volume_flyout.map(|(_, t)| t),
            HitTarget::InfoOpenLocation => self.info_open_location,
            other => self
                .top_buttons
                .iter()
                .chain(self.bottom_buttons.iter())
                .find(|(t, _)| *t == other)
                .map(|(_, r)| *r),
        }
    }

    pub fn timestamp_rect(&self, x: i32) -> Option<DirtyRect> {
        let seek = self.seek_track?;
        let width = 84.min(self.stage_rect.2);
        let left = (x - width / 2).clamp(0, self.stage_rect.2 - width);
        let top = (seek.1 - 36).max(0);
        Some((left, top, left + width, top + 30))
    }

    /// Map an X pixel coordinate along `seek_track` to `[0.0, 1.0]`.
    pub fn seek_fraction_at(&self, x: i32) -> f64 {
        let Some(st) = self.seek_track else {
            return 0.0;
        };
        let span = (st.2 - st.0).max(1) as f64;
        ((x - st.0) as f64 / span).clamp(0.0, 1.0)
    }

    /// Map an X pixel coordinate along `seek_track` to a timestamp in 100 ns ticks.
    pub fn pos_100ns_at(&self, x: i64, duration_100ns: i64) -> i64 {
        if duration_100ns <= 0 {
            return 0;
        }
        let frac = self.seek_fraction_at(x as i32);
        ((frac * duration_100ns as f64).round() as i64).clamp(0, duration_100ns)
    }

    /// Map an X pixel coordinate along the volume flyout slider to `[0.0, 1.0]`.
    pub fn volume_at(&self, x: i32) -> f32 {
        let Some((_, track)) = self.volume_flyout else {
            return DEFAULT_VOLUME;
        };
        let span = (track.2 - track.0).max(1) as f32;
        ((x - track.0) as f32 / span).clamp(0.0, 1.0)
    }
}

/// Format a playback speed multiplier in German locale style (`"1,0x"`, `"1,25x"`, `"1,5x"`).
pub fn format_speed_de(speed: f32) -> String {
    let s = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        1.0
    };
    let hundredths = (s * 100.0).round() as i32;
    let raw = if hundredths % 10 == 0 {
        format!("{:.1}x", hundredths as f32 / 100.0)
    } else {
        format!("{:.2}x", hundredths as f32 / 100.0)
    };
    raw.replace('.', ",")
}

/// Format a video frame rate in German locale style (`"30 fps"`, `"29,97 fps"`).
pub fn format_fps_de(fps: f64) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        return "-".to_string();
    }
    let rounded = fps.round();
    if (fps - rounded).abs() < 0.01 {
        format!("{rounded:.0} fps")
    } else {
        format!("{fps:.2} fps")
            .replace("0 fps", " fps")
            .replace('.', ",")
    }
}

/// Format audio stream metadata in German locale style (`"48,0 kHz, 2 Kanäle"`).
pub fn format_audio_info_de(sample_rate: u32, channels: u16) -> String {
    if sample_rate == 0 || channels == 0 {
        return "Kein Audio".to_string();
    }
    let khz = format!("{:.1}", sample_rate as f64 / 1000.0).replace('.', ",");
    let ch_word = if channels == 1 { "Kanal" } else { "Kanäle" };
    format!("{khz} kHz, {channels} {ch_word}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_natural_sort_wrap_and_shuffle() {
        let mut pl = VideoPlaylist::from_paths(
            vec![
                PathBuf::from("clip10.mp4"),
                PathBuf::from("clip2.mp4"),
                PathBuf::from("clip1.MP4"),
                PathBuf::from("clip3.mp4"),
            ],
            Some(Path::new("clip2.mp4")),
        );
        assert_eq!(pl.len(), 4);
        assert_eq!(pl.index, 1);
        assert_eq!(pl.next(), Some(Path::new("clip3.mp4")));
        assert_eq!(pl.next(), Some(Path::new("clip10.mp4")));
        assert_eq!(pl.prev(), Some(Path::new("clip3.mp4")));

        pl.rebuild_shuffle(42);
        assert_eq!(pl.shuffle_order.len(), 4);
        assert_eq!(pl.shuffle_order[0], pl.index);
        let mut seen = vec![pl.index];
        for _ in 0..3 {
            pl.next();
            seen.push(pl.index);
        }
        seen.sort();
        assert_eq!(seen, vec![0, 1, 2, 3]);
        pl.clear_shuffle();
        assert!(pl.shuffle_order.is_empty());
    }

    #[test]
    fn media_title_stem_strips_extension() {
        assert_eq!(media_title_stem("sample-silent.mp4"), "sample-silent");
        assert_eq!(media_title_stem("C:\\Videos\\demo.clip.mkv"), "demo.clip");
        assert_eq!(media_title_stem(""), "");
    }

    #[test]
    fn seek_skip_intervals_and_volume_math() {
        let layout = Layout::compute(2560, 1440, false, false, false, true, true);
        let st = layout.seek_track.unwrap();
        assert_eq!(st.0, PlayerTheme::SEEK_LEFT_PAD);
        assert_eq!(st.2, 2560 - PlayerTheme::SEEK_RIGHT_PAD);
        assert_eq!(layout.seek_fraction_at(st.0 - 50), 0.0);
        assert_eq!(layout.seek_fraction_at(st.2 + 50), 1.0);
        let mid_x = (st.0 + st.2) / 2;
        assert!((layout.seek_fraction_at(mid_x) - 0.5).abs() < 0.01);
        assert_eq!(layout.pos_100ns_at(mid_x as i64, 50_000_000), 25_000_000);

        let (_, vtrack) = layout.volume_flyout.unwrap();
        assert_eq!(layout.volume_at(vtrack.0 - 10), 0.0);
        assert_eq!(layout.volume_at(vtrack.2 + 10), 1.0);
        assert!((layout.volume_at((vtrack.0 + vtrack.2) / 2) - 0.5).abs() < 0.02);

        let mut player = PlayerState::default();
        player.info.duration_100ns = 600_000_000; // 60 s
        assert_eq!(player.seek_relative(SKIP_FWD_100NS), 300_000_000);
        assert_eq!(player.seek_relative(-SKIP_BACK_100NS), 200_000_000);
        player.set_volume(f32::NAN);
        assert_eq!(player.volume, DEFAULT_VOLUME);
    }

    #[test]
    fn full_client_stage_and_overlay_hit_testing() {
        let normal = Layout::compute(2560, 1440, false, false, false, true, false);
        assert_eq!(normal.stage_rect, (0, 0, 2560, 1440));
        assert_eq!(normal.top_bar, Some((0, 0, 2560, PlayerTheme::TOP_BAR_H)));
        assert_eq!(
            normal.bottom_bar,
            Some((0, 1440 - PlayerTheme::BOTTOM_BAR_H, 2560, 1440))
        );
        for target in [
            HitTarget::Home,
            HitTarget::SeekTrack,
            HitTarget::Shuffle,
            HitTarget::Prev,
            HitTarget::SkipBack10,
            HitTarget::PlayPause,
            HitTarget::SkipFwd30,
            HitTarget::Next,
            HitTarget::Repeat,
            HitTarget::Subtitles,
            HitTarget::Volume,
            HitTarget::Fullscreen,
            HitTarget::MiniPlayer,
            HitTarget::More,
        ] {
            let r = normal.rect_of(target).expect("missing control rect");
            let cx = (r.0 + r.2) / 2;
            let cy = (r.1 + r.3) / 2;
            assert_eq!(
                normal.hit_test(cx, cy).map(|(t, _)| t),
                Some(target),
                "hit test failed for {target:?}"
            );
        }

        // Hidden chrome exposes pure edge-to-edge stage with zero bars.
        let hidden = Layout::compute(1280, 720, false, false, false, false, false);
        assert_eq!(hidden.stage_rect, (0, 0, 1280, 720));
        assert!(hidden.top_bar.is_none());
        assert!(hidden.bottom_bar.is_none());
        assert!(hidden.hit_test(640, 700).is_none());

        // Mini-player compact 480x270 layout.
        let mini = Layout::compute(
            PlayerTheme::MINI_W,
            PlayerTheme::MINI_H,
            false,
            false,
            true,
            true,
            false,
        );
        assert!(mini.top_bar.is_none());
        assert!(mini.rect_of(HitTarget::PlayPause).is_some());
        assert!(mini.rect_of(HitTarget::MiniPlayer).is_some());
    }

    #[test]
    fn measured_controls_and_hover_bounds() {
        let layout = Layout::compute(2560, 1440, false, false, false, true, false);
        assert_eq!(
            layout.rect_of(HitTarget::PlayPause),
            Some((1252, 1370, 1308, 1426))
        );
        assert_eq!(
            layout.rect_of(HitTarget::Subtitles),
            Some((2342, 1378, 2382, 1418))
        );
        let mini = Layout::compute(480, 270, false, false, true, true, false);
        assert_eq!(mini.timestamp_rect(12).unwrap().0, 0);
        assert_eq!(mini.timestamp_rect(467).unwrap().2, 480);
        assert_eq!(mini.timestamp_rect(200).unwrap().0, 158);
    }

    #[test]
    fn settings_round_trip_and_formatters() {
        let dir = std::env::temp_dir().join(format!("reforge-player-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("player.json");
        let s = PlayerSettings {
            window: Some(WindowRect {
                x: 40,
                y: 50,
                width: 1280,
                height: 720,
                maximized: false,
            }),
            volume: 0.65,
            muted: true,
            loop_enabled: true,
            shuffle_enabled: true,
            subtitles_enabled: false,
            show_info: true,
        };
        reforge_kit::settings::save_json_atomic(&path, &s).unwrap();
        let back: PlayerSettings = reforge_kit::settings::load_json_or_default(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s, back);

        assert_eq!(format_speed_de(0.25), "0,25x");
        assert_eq!(format_speed_de(0.5), "0,5x");
        assert_eq!(format_speed_de(1.25), "1,25x");
        assert_eq!(format_fps_de(30.0), "30 fps");
        assert_eq!(format_audio_info_de(48_000, 2), "48,0 kHz, 2 Kanäle");
    }

    #[test]
    fn speed_seek_extremes_and_narrow_640x480_layout() {
        let mut p = PlayerState::default();
        p.info.duration_100ns = 50_000_000; // 5 s
        p.set_pos_clamped(-1000);
        assert_eq!(p.pos_100ns, 0);
        p.set_pos_clamped(50_000_000 - 1);
        assert_eq!(p.pos_100ns, 49_999_999);
        p.set_pos_clamped(999_999_999);
        assert_eq!(p.pos_100ns, 50_000_000);
        assert_eq!(p.seek_relative(i64::MAX), 50_000_000);
        assert_eq!(p.seek_relative(i64::MIN), 0);

        p.set_speed(0.25);
        assert!((p.speed - 0.25).abs() < 1e-6);
        p.set_speed(0.01);
        assert!((p.speed - 0.25).abs() < 1e-6);
        p.set_speed(2.0);
        assert!((p.speed - 2.0).abs() < 1e-6);
        p.set_speed(9.0);
        assert!((p.speed - 2.0).abs() < 1e-6);
        p.set_speed(f32::NAN);
        assert!((p.speed - 2.0).abs() < 1e-6);

        let narrow = Layout::compute(640, 480, false, false, false, true, false);
        let btns = &narrow.bottom_buttons;
        for (i, (a, ra)) in btns.iter().enumerate() {
            for (b, rb) in &btns[i + 1..] {
                assert!(
                    ra.2 <= rb.0 || rb.2 <= ra.0 || ra.3 <= rb.1 || rb.3 <= ra.1,
                    "640x480 bottom overlap: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn autoplay_on_open_policy() {
        assert!(should_autoplay_on_open(true, false, false));
        assert!(should_autoplay_on_open(true, false, true));
        assert!(!should_autoplay_on_open(true, true, false));
        assert!(should_autoplay_on_open(true, true, true));
        assert!(!should_autoplay_on_open(false, false, false));
        assert!(!should_autoplay_on_open(false, true, false));
        assert!(!should_autoplay_on_open(false, false, true));
        assert!(!should_autoplay_on_open(false, true, true));
    }

    #[test]
    fn no_em_dash_in_player_sources() {
        for (name, src) in [
            ("drawer.rs", include_str!("drawer.rs")),
            ("upscale.rs", include_str!("upscale.rs")),
            ("window/overlays.rs", include_str!("window/overlays.rs")),
            ("main.rs", include_str!("main.rs")),
            ("theme.rs", include_str!("theme.rs")),
            ("subtitles.rs", include_str!("subtitles.rs")),
            ("state.rs", include_str!("state.rs")),
            ("window.rs", include_str!("window.rs")),
        ] {
            assert!(!src.contains('\u{2014}'), "em-dash found in {name}");
        }
    }
}
