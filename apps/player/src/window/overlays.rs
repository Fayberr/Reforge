//! Transient controls. Folder metadata is queried off the UI and decode threads.
use super::*;
use crate::{drawer::Drawer, subtitles};
use reforge_win::media_meta::{MediaKind, MediaWorker};

#[derive(Default)]
pub(super) struct Durations {
    values: HashMap<PathBuf, Option<String>>,
    results: Option<mpsc::Receiver<(PathBuf, Option<String>)>>,
    requests: Option<mpsc::Sender<PathBuf>>,
}

impl Durations {
    fn request(&mut self, hwnd: HWND, items: &[PathBuf]) {
        if self.requests.is_none() {
            let (send, paths) = mpsc::channel::<PathBuf>();
            let (results, receive) = mpsc::channel();
            let target = SendHwnd(hwnd.0 as isize);
            thread::spawn(move || {
                let Ok(worker) = MediaWorker::start() else {
                    return;
                };
                for path in paths {
                    let duration = worker
                        .item(&path.to_string_lossy())
                        .and_then(|item| item.metadata(MediaKind::Video, || true).duration)
                        .map(|ticks| format_time_hms_100ns(ticks as i64));
                    if results.send((path, duration)).is_err() {
                        break;
                    }
                    target.post_frame_ready();
                }
            });
            self.requests = Some(send);
            self.results = Some(receive);
        }
        if let Some(send) = &self.requests {
            for path in items {
                if !self.values.contains_key(path) {
                    self.values.insert(path.clone(), None);
                    let _ = send.send(path.clone());
                }
            }
        }
    }

    fn collect(&mut self) {
        if let Some(results) = &self.results {
            self.values.extend(results.try_iter());
        }
    }
}

const OFF: usize = 1;
const FIRST_TRACK: usize = 2;

pub(super) struct TrackPicker {
    pub(super) spec: MenuSpec,
    pub(super) paths: Vec<PathBuf>,
}

impl PlayerHandler {
    pub(super) fn track_picker(&self) -> TrackPicker {
        let st = self.state.borrow();
        let paths = st
            .playlist
            .current()
            .map(subtitles::discover)
            .unwrap_or_default();
        let active = self
            .subtitles
            .as_ref()
            .and_then(|s| s.source_path.as_ref())
            .filter(|_| st.subtitles_enabled)
            .and_then(|p| {
                paths
                    .iter()
                    .position(|path| path.as_os_str().eq_ignore_ascii_case(p.as_os_str()))
            });
        let mut entries = vec![MenuEntry::item(OFF, "Untertitel aus").radio(active.is_none())];
        for (i, path) in paths.iter().enumerate() {
            let title = path.file_name().unwrap_or_default().to_string_lossy();
            entries.push(MenuEntry::item(FIRST_TRACK + i, title).radio(active == Some(i)));
        }
        let audio = if st.info.has_audio {
            format!(
                "Audio: {}",
                format_audio_info_de(st.info.audio_sample_rate, st.info.audio_channels)
            )
        } else {
            "Keine Audiospur".to_owned()
        };
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(0, audio).enabled(false));
        TrackPicker {
            spec: MenuSpec::new(entries),
            paths,
        }
    }

    pub(super) fn choose_track(&mut self, hwnd: HWND, paths: &[PathBuf], id: usize) {
        if id == OFF {
            self.state.borrow_mut().subtitles_enabled = false;
        } else if let Some(path) = id.checked_sub(FIRST_TRACK).and_then(|i| paths.get(i)) {
            let Some(track) = SubtitleTrack::load(path) else {
                return;
            };
            self.subtitles = Some(track);
            let mut st = self.state.borrow_mut();
            st.has_subtitles = true;
            st.subtitles_enabled = true;
        } else {
            return;
        }
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    pub(super) fn drawer(&self) -> Option<Drawer> {
        let first = self.drawer_first?;
        Drawer::new(
            &self.layout.borrow(),
            self.state.borrow().playlist.len(),
            first,
        )
    }

    pub(super) fn set_drawer(&mut self, hwnd: HWND, first: Option<usize>) {
        self.drawer_first = first;
        self.drawer_hover = None;
        if let Some(view) = self.drawer() {
            self.drawer_first = Some(view.first);
            self.state.borrow_mut().volume_flyout_open = false;
            let st = self.state.borrow();
            self.durations.request(
                hwnd,
                &st.playlist.items[view.first..view.first + view.count],
            );
        } else {
            self.drawer_first = None;
        }
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        app::invalidate(hwnd);
    }

    pub(super) fn paint_drawer(&mut self, ctx: &mut PaintCtx<'_, HitTarget>) {
        let Some(view) = self.drawer() else { return };
        self.durations.collect();
        let st = self.state.borrow();
        let (x, y, right, bottom) = view.bounds;
        let surf = overlay_text_surface();
        fill_rounded_rect_alpha(ctx.canvas, view.bounds, 10.0, 0x151515, 0.94);
        self.fonts.title_bold.draw_on_surface(
            ctx.canvas,
            (x + 16, y + 12),
            "Wiedergabeliste",
            0xffffff,
            255,
            surf,
        );
        for slot in 0..view.count {
            let i = view.first + slot;
            let path = &st.playlist.items[i];
            let active = i == st.playlist.index;
            let row = view.row(slot);
            let hover = self.drawer_hover == Some(i);
            if active || hover {
                fill_rounded_rect_alpha(
                    ctx.canvas,
                    row,
                    5.0,
                    0xffffff,
                    if hover { 0.14 } else { 0.09 },
                );
            }
            if active {
                fill_rounded_rect_alpha(
                    ctx.canvas,
                    (row.0, row.1 + 9, row.0 + 3, row.3 - 9),
                    1.5,
                    PlayerTheme::ACCENT,
                    1.0,
                );
            }
            let ty = row.1 + 11;
            let number = (i + 1).to_string();
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (x + 40 - self.fonts.small.width(&number), ty + 1),
                &number,
                PlayerTheme::TEXT_MUTED,
                255,
                surf,
            );
            let time = if active && st.info.duration_100ns > 0 {
                format_time_hms_100ns(st.info.duration_100ns)
            } else {
                self.durations
                    .values
                    .get(path)
                    .and_then(Option::as_deref)
                    .unwrap_or("--:--:--")
                    .to_owned()
            };
            let tx = right - 18 - self.fonts.small.width(&time);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = self.fonts.body_semi.fit(&name, tx - x - 62);
            self.fonts.body_semi.draw_on_surface(
                ctx.canvas,
                (x + 52, ty),
                &text,
                0xffffff,
                255,
                surf,
            );
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (tx, ty + 1),
                &time,
                PlayerTheme::TEXT_MUTED,
                255,
                surf,
            );
        }
        let total = st.playlist.len();
        if total > view.count {
            let top = view.row(0).1;
            let height = bottom - 8 - top;
            let thumb = (height * view.count as i32 / total as i32).max(16);
            let y = top + ((height - thumb) as usize * view.first / (total - view.count)) as i32;
            fill_rounded_rect_alpha(
                ctx.canvas,
                (right - 5, y, right - 2, y + thumb),
                1.5,
                0xffffff,
                0.48,
            );
        }
    }

    pub(super) fn paint_timestamp(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        if ctx.hover.current() != Some(HitTarget::SeekTrack) {
            return;
        }
        let Some(x) = self.seek_hover else { return };
        let Some(rect) = layout.timestamp_rect(x) else {
            return;
        };
        let time = format_time_hms_100ns(
            layout.pos_100ns_at(x.into(), self.state.borrow().info.duration_100ns),
        );
        fill_rounded_rect_alpha(ctx.canvas, rect, 9.0, 0x202020, 0.97);
        let tx = (rect.0 + rect.2 - self.fonts.body_semi.width(&time)) / 2;
        self.fonts.body_semi.draw_on_surface(
            ctx.canvas,
            (tx, rect.1 + 6),
            &time,
            0xffffff,
            255,
            overlay_text_surface(),
        );
    }
}
