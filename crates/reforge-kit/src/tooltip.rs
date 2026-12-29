//! Shared dark Fluent tooltip dwell state machine, line wrapper and passive popup renderer.

pub const TIMER: usize = 0xF01B;
/// How long stock rests before a tooltip, by kind (timed on screen 2026-12-24): the rounded ones
/// of controls, then the classic ones of files, of the status bar's view buttons and of the window
/// buttons.
pub const DWELL_MS: u32 = 880;
pub const ITEM_DWELL_MS: u32 = 1000;
pub const HELP_DWELL_MS: u32 = 500;
pub const CAPTION_DWELL_MS: u32 = 1500;

/// Stock Win11 control tooltip metrics (measured 2026-12-21): 32 px high, 10 px horizontal padding,
/// `#2e2e2e` surface.
pub const CHROME_TIP_H: i32 = 32;
/// Each further line of a control tooltip (measured on `Start`'s two line one).
pub const CHROME_LINE_H: i32 = 16;
pub const CHROME_TIP_PAD: i32 = 10;
/// The widest a control tooltip gets before its text wraps.
pub const CHROME_TIP_MAX_W: i32 = 320;
pub const CHROME_TIP_TEXT_Y: i32 = 7;
pub const CHROME_TIP_BG: u32 = 0x2e2e2e;

/// Top left corner of a control tooltip `w` by `h` for a pointer at `(x, y)`, as stock places it:
/// centred on the pointer and ending 20 px above it, or starting 20 px below it when there is no
/// room above `work_top` (measured 2026-12-24, docs/experiments/popup-frame-2026-12-24.md).
pub fn pointer_origin((x, y): (i32, i32), w: i32, h: i32, work_top: i32) -> (i32, i32) {
    let above = y - POINTER_GAP - h;
    let top = if above >= work_top {
        above
    } else {
        y + POINTER_GAP
    };
    (x - (w + 1) / 2, top)
}

const POINTER_GAP: i32 = 20;

/// Top left corner of a tooltip `w` by `h` centred over the screen rectangle
/// `(left, top, right, bottom)`, its bottom `gap` px above it, or below it when there is no room
/// above `work_top`. `Start` places its item tooltips like this (measured 2026-12-24).
pub fn over_origin(
    (left, top, right, bottom): (i32, i32, i32, i32),
    w: i32,
    h: i32,
    gap: i32,
    work_top: i32,
) -> (i32, i32) {
    let above = top - gap - h;
    let y = if above >= work_top {
        above
    } else {
        bottom + gap
    };
    ((left + right - w) / 2, y)
}

/// Wrap `lines` to fit inside `max_w` using `measure`, capped at `max_out` lines.
/// Returns `(wrapped_lines, was_truncated)`.
pub fn wrap_lines_with(
    lines: &[String],
    max_w: i32,
    max_out: usize,
    mut measure: impl FnMut(&str) -> i32,
) -> (Vec<String>, bool) {
    if max_out == 0 || max_w <= 0 {
        return (Vec::new(), !lines.is_empty());
    }
    let mut out = Vec::new();
    let mut truncated = false;
    for raw in lines {
        if out.len() >= max_out {
            truncated = true;
            break;
        }
        if raw.is_empty() || measure(raw) <= max_w {
            out.push(raw.clone());
            continue;
        }
        let mut rest = raw.as_str();
        while !rest.is_empty() {
            if out.len() >= max_out {
                truncated = true;
                break;
            }
            if measure(rest) <= max_w {
                out.push(rest.to_string());
                break;
            }
            let chars: Vec<(usize, char)> = rest.char_indices().collect();
            let mut fit_end = chars.get(1).map_or(rest.len(), |(b, _)| *b);
            let mut last_space: Option<usize> = None;
            for idx in 1..=chars.len() {
                let end = if idx == chars.len() {
                    rest.len()
                } else {
                    chars[idx].0
                };
                if measure(&rest[..end]) > max_w {
                    break;
                }
                fit_end = end;
                let ch = chars[idx - 1].1;
                if ch == ' ' || ch == '/' || ch == '-' || ch == '_' || ch == '.' {
                    last_space = Some(end);
                } else if ch == '\\' {
                    // Windows breaks before a backslash, not after it.
                    last_space = Some(end - 1);
                }
            }
            let split = last_space
                .filter(|&b| b > 0 && b < rest.len() && b >= fit_end / 2)
                .unwrap_or(fit_end);
            out.push(rest[..split].trim_end().to_string());
            rest = rest[split..].trim_start_matches(' ');
        }
    }
    (out, truncated)
}

/// Wrap tooltip text to at most 10 lines inside `width`, appending an ellipsis if truncated.
pub fn layout_lines(lines: &[String], width: i32, measure: impl FnMut(&str) -> i32) -> Vec<String> {
    let (mut out, truncated) = wrap_lines_with(lines, width, 10, measure);
    if truncated && let Some(last) = out.last_mut() {
        last.push('…');
    }
    out
}

/// Hover dwell state machine: a new target arms once; motion inside the same target leaves its
/// dwell timer running; dismissal requires leaving before re-arming.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dwell {
    row: Option<usize>,
    shown: bool,
}

impl Dwell {
    pub fn current(&self) -> Option<usize> {
        self.row
    }

    /// A new item arms once. Motion inside the same item leaves its original dwell intact.
    pub fn hover(&mut self, row: Option<usize>) -> bool {
        if self.row == row {
            return false;
        }
        self.row = row;
        self.shown = false;
        row.is_some()
    }

    pub fn fire(&mut self) -> Option<usize> {
        if self.shown {
            None
        } else {
            self.shown = true;
            self.row
        }
    }
}

#[cfg(windows)]
mod native {
    use windows::Win32::Foundation::{HWND, POINT};

    use super::{
        CHROME_LINE_H, CHROME_TIP_BG, CHROME_TIP_H, CHROME_TIP_MAX_W, CHROME_TIP_PAD,
        CHROME_TIP_TEXT_Y, layout_lines,
    };
    use crate::uitext::UiText;

    thread_local! {
        static SUPPRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub fn suppress() {
        SUPPRESSED.with(|value| value.set(true));
    }

    /// Lets a selftest show tooltips, which diagnostic mode otherwise suppresses.
    pub fn force_for_test(on: bool) {
        FORCED.with(|value| value.set(on));
    }

    pub fn is_suppressed() -> bool {
        !FORCED.with(std::cell::Cell::get)
            && (SUPPRESSED.with(std::cell::Cell::get) || crate::diagnostic::is_diagnostic())
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum TooltipStyle {
        /// Single-line control tooltip (32 px high, `#2e2e2e` surface).
        Chrome,
        /// The classic multi-line tooltip of a file or folder (the shell's info tip).
        InfoTip,
        /// The classic box around a sentence of help, wrapped.
        Help,
        /// The light classic box of the minimize and close buttons.
        Caption,
    }

    /// Passive dark Fluent tooltip popup with size/text inspection for self-tests.
    #[derive(Default)]
    pub struct TooltipPopup {
        popup: Option<Window>,
        shown: Option<(String, (i32, i32))>,
    }

    /// The window of an open tooltip, held so that it closes on drop.
    enum Window {
        Framed {
            _popup: reforge_win::popup::PassivePopup,
        },
        InfoTip {
            _popup: reforge_win::infotip::Popup,
        },
    }

    impl TooltipPopup {
        /// The first line and `(width, height)` of the visible tooltip, if one is open.
        pub fn showing(&self) -> Option<(&str, (i32, i32))> {
            self.popup.as_ref()?;
            self.shown
                .as_ref()
                .map(|(text, size)| (text.as_str(), *size))
        }

        pub fn dismiss(&mut self) {
            self.popup = None;
            self.shown = None;
        }

        /// Show `lines` with the tooltip's top left corner at the screen position `at`.
        pub fn show(
            &mut self,
            owner: HWND,
            at: POINT,
            lines: &[String],
            style: TooltipStyle,
        ) -> bool {
            self.open(owner, lines, style, at, |_, _| (at.x, at.y))
        }

        /// Show `lines` where stock puts a control's tooltip: relative to the pointer.
        pub fn show_at_pointer(
            &mut self,
            owner: HWND,
            pointer: POINT,
            lines: &[String],
            style: TooltipStyle,
        ) -> bool {
            let work = reforge_win::dark_mode::monitor_work_area(pointer);
            self.open(owner, lines, style, pointer, |w, h| {
                super::pointer_origin((pointer.x, pointer.y), w, h, work.top)
            })
        }

        /// Show `lines` centred over the screen rectangle `item`, `gap` px above it.
        pub fn show_over(
            &mut self,
            owner: HWND,
            item: (i32, i32, i32, i32),
            gap: i32,
            lines: &[String],
            style: TooltipStyle,
        ) -> bool {
            let near = POINT {
                x: (item.0 + item.2) / 2,
                y: item.1,
            };
            let work = reforge_win::dark_mode::monitor_work_area(near);
            self.open(owner, lines, style, near, |w, h| {
                super::over_origin(item, w, h, gap, work.top)
            })
        }

        /// Draw the tooltip and put its panel where `place(width, height)` says, kept inside the
        /// monitor of `near`.
        fn open(
            &mut self,
            owner: HWND,
            lines: &[String],
            style: TooltipStyle,
            near: POINT,
            place: impl FnOnce(i32, i32) -> (i32, i32),
        ) -> bool {
            let first_line = lines.first().cloned().unwrap_or_default();
            let classic = match style {
                TooltipStyle::Chrome => None,
                TooltipStyle::InfoTip => Some(reforge_win::infotip::Look::Item),
                TooltipStyle::Help => Some(reforge_win::infotip::Look::Help),
                TooltipStyle::Caption => Some(reforge_win::infotip::Look::Caption),
            };
            if let Some(look) = classic {
                let (x, y) = place(0, 0);
                let Some(popup) =
                    reforge_win::infotip::show(owner, (x, y), &lines.join("\n"), look)
                else {
                    return false;
                };
                self.shown = Some((first_line, popup.size()));
                self.popup = Some(Window::InfoTip { _popup: popup });
                return true;
            }
            let font = UiText::new(12, 400);
            let work = reforge_win::dark_mode::monitor_work_area(near);
            let room = CHROME_TIP_MAX_W - 2 * CHROME_TIP_PAD;
            let room = room.min((work.right - work.left - 32).max(1));
            let lines = layout_lines(lines, room, |s| font.width_ceil(s));
            let pad = CHROME_TIP_PAD;
            let w = (lines.iter().map(|s| font.width_ceil(s)).max().unwrap_or(0) + 2 * pad)
                .min(room + 2 * pad);
            let h = CHROME_TIP_H + (lines.len() as i32 - 1).max(0) * CHROME_LINE_H;
            let Ok(mut canvas) = reforge_ui::Canvas::new(w, h) else {
                return false;
            };
            canvas.fill_rect(0, 0, w, h, CHROME_TIP_BG);
            for (i, line) in lines.iter().enumerate() {
                font.draw(
                    &mut canvas,
                    pad,
                    CHROME_TIP_TEXT_Y + i as i32 * CHROME_LINE_H,
                    &font.fit(line, w - 2 * pad),
                    0xffffff,
                );
            }
            reforge_win::frame::flush();
            let framed = crate::popup_frame::frame(
                canvas.pixels(),
                w,
                h,
                crate::popup_frame::TOOLTIP_RADIUS,
            );
            let (mut x, mut y) = place(w, h);
            x = x.clamp(work.left, (work.right - w).max(work.left));
            if y + h > work.bottom {
                y = (y - h - 24).max(work.top);
            }
            match reforge_win::popup::PassivePopup::layered(
                owner,
                (
                    x - crate::popup_frame::SHADOW_LEFT,
                    y - crate::popup_frame::SHADOW_TOP,
                ),
                (framed.width, framed.height),
                &framed.pixels,
            ) {
                Ok(popup) => {
                    self.popup = Some(Window::Framed { _popup: popup });
                    self.shown = Some((first_line, (w, h)));
                    true
                }
                Err(_) => false,
            }
        }
    }
}

#[cfg(windows)]
pub use native::{TooltipPopup, TooltipStyle, force_for_test, is_suppressed, suppress};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwell_arms_once_and_requires_leave() {
        let mut d = Dwell::default();
        assert!(d.hover(Some(3)));
        assert_eq!(d.current(), Some(3));
        assert!(!d.hover(Some(3)));
        assert_eq!(d.fire(), Some(3));
        assert_eq!(d.fire(), None);
        assert!(!d.hover(None));
        assert!(d.hover(Some(3)));
        assert_eq!(d.fire(), Some(3));
    }

    #[test]
    fn control_tooltips_sit_by_the_pointer_like_stocks() {
        // Stock, measured: "Layout- und Ansichtsoptionen." 187 wide at pointer (570, 113), and
        // "Weitere Infos" 92 wide at (655, 113).
        assert_eq!(pointer_origin((570, 113), 187, 32, 0), (476, 61));
        assert_eq!(pointer_origin((655, 113), 92, 32, 0), (609, 61));
        // "Neuer Tab (STRG+T)" 129 wide at (278, 24) with no room above.
        assert_eq!(pointer_origin((278, 24), 129, 32, 0), (213, 44));
    }

    #[test]
    fn item_tooltips_sit_centred_over_the_item() {
        // Stock on `Start`: a recent file's row and a pinned Quick access tile.
        assert_eq!(
            over_origin((291, 296, 1238, 336), 111, 32, 2, 0),
            (709, 262)
        );
        assert_eq!(over_origin((575, 244, 839, 302), 146, 48, 0, 0), (634, 196));
        assert_eq!(over_origin((10, 5, 210, 45), 100, 32, 2, 0), (60, 47));
    }

    #[test]
    fn long_paths_wrap_before_a_backslash() {
        // Stock's Gallery tooltip, at one unit per character.
        let line = "Pfad: a (C:\\Benutzer\\derfa\\Bilder)".to_string();
        let out = layout_lines(&[line], 24, |s| s.chars().count() as i32);
        assert_eq!(out, ["Pfad: a (C:\\Benutzer", "\\derfa\\Bilder)"]);
    }

    #[test]
    fn layout_wraps_and_truncates() {
        let lines = layout_lines(&["Ä文".repeat(100)], 20, |s| s.chars().count() as i32 * 5);
        assert_eq!(lines.len(), 10);
        assert!(lines.last().unwrap().ends_with('…'));
        assert!(lines.iter().all(|l| l.chars().count() <= 5));
        assert!(layout_lines(&["name".into()], 0, |s| s.len() as i32).is_empty());
    }
}
