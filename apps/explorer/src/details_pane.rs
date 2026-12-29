//! Mutually exclusive right panes and asynchronous selection details.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightPaneMode {
    #[default]
    None,
    Preview,
    Details,
}

impl RightPaneMode {
    pub fn toggle(self, requested: Self) -> Self {
        if self == requested {
            Self::None
        } else {
            requested
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panes_are_exclusive_and_toggle_closed() {
        let mut mode = RightPaneMode::None;
        mode = mode.toggle(RightPaneMode::Preview);
        assert_eq!(mode, RightPaneMode::Preview);
        mode = mode.toggle(RightPaneMode::Details);
        assert_eq!(mode, RightPaneMode::Details);
        assert_eq!(mode.toggle(RightPaneMode::Details), RightPaneMode::None);
        assert_eq!(mode.toggle(RightPaneMode::Preview), RightPaneMode::Preview);
    }
}

#[cfg(windows)]
pub use native::{DetailsAction, DetailsPane};

#[cfg(windows)]
mod native {
    use crate::{menu_icons::CtxIcon, preview::win::PreviewTarget, uitext::UiText};
    use reforge_ui::Canvas;
    use reforge_win::media_meta::{MediaWorker, ThumbBitmap, file_ext_lower, media_kind};
    use std::sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    };

    const BG: u32 = 0x191919;
    const HERO_BG: u32 = 0x222222;
    const DIVIDER: u32 = 0x2b2b2b;
    const HERO_MAX_H: i32 = 221;
    const PAD_X: i32 = 23;
    const PAD_R: i32 = 21;
    const KEY_COLOR: u32 = 0xcbcbcb;
    const VAL_COLOR: u32 = 0xcbcbcb;
    const PILL_TEXT_COLOR: u32 = 0xffffff;
    const PILL_BG: u32 = 0x272727;
    const PILL_HOVER_BG: u32 = 0x383838;
    const PILL_BORDER: u32 = 0x292929;
    const PILL_TOP_BORDER: u32 = 0x2f2f2f;
    const PILL_HOVER_BORDER: u32 = 0x454545;
    const MULTI_BANNER: &str = "Wählen Sie eine einzelne Datei aus, um weitere Informationen zu erhalten und Ihre Cloudinhalte zu teilen.";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum DetailsAction {
        Share,
        Properties,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum RequestKey {
        File {
            path: String,
            modified: u64,
            size: u64,
        },
        EmptyFolder(String),
    }

    struct Request {
        generation: u64,
        path: String,
        folder_hero: bool,
    }
    #[derive(Default)]
    struct Slot {
        request: Option<Request>,
        closed: bool,
    }
    struct Loaded {
        type_name: String,
        rows: Vec<(String, String)>,
        image: Option<ThumbBitmap>,
    }

    fn rect_contains(r: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
        x >= r.0 && x < r.2 && y >= r.1 && y < r.3
    }

    fn draw_ctx_sprite(canvas: &mut Canvas, icon: CtxIcon, x: i32, y: i32) {
        for (n, &rgb) in icon.pixels().iter().enumerate() {
            if rgb != 0 {
                canvas.fill_rect(x + (n % 16) as i32, y + (n / 16) as i32, 1, 1, rgb);
            }
        }
    }

    pub struct DetailsPane {
        title: UiText,
        body: UiText,
        banner: UiText,
        heading: UiText,
        key: Option<RequestKey>,
        loaded: Option<Loaded>,
        share_rect: Option<(i32, i32, i32, i32)>,
        props_rect: Option<(i32, i32, i32, i32)>,
        hovered: Option<DetailsAction>,
        generation: Arc<AtomicU64>,
        slot: Arc<(Mutex<Slot>, Condvar)>,
        result: Arc<Mutex<Option<(u64, Loaded)>>>,
    }

    impl DetailsPane {
        pub fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
            let generation = Arc::new(AtomicU64::new(0));
            let slot = Arc::new((Mutex::new(Slot::default()), Condvar::new()));
            let result = Arc::new(Mutex::new(None));
            let (g, s, r) = (generation.clone(), slot.clone(), result.clone());
            std::thread::spawn(move || {
                let worker = MediaWorker::start().ok();
                loop {
                    let request = {
                        let (lock, wake) = &*s;
                        let Ok(mut slot) = lock.lock() else {
                            break;
                        };
                        while slot.request.is_none() && !slot.closed {
                            let Ok(next) = wake.wait(slot) else {
                                return;
                            };
                            slot = next;
                        }
                        if slot.closed {
                            break;
                        }
                        slot.request.take().unwrap()
                    };
                    let current = || g.load(Ordering::Relaxed) == request.generation;
                    let mut loaded = Loaded {
                        type_name: String::new(),
                        rows: Vec::new(),
                        image: None,
                    };
                    if let Some(item) = worker.as_ref().and_then(|w| w.item(&request.path)) {
                        if request.folder_hero {
                            if current() {
                                loaded.image = item
                                    .image(160, false, "", current)
                                    .map(|bitmap| bitmap.scale_into(160));
                            }
                        } else {
                            loaded.type_name = item.type_name().unwrap_or_default();
                            let ext = file_ext_lower(&request.path);
                            if current() {
                                loaded.image = item
                                    .image(320, true, &ext, current)
                                    .map(|bitmap| bitmap.scale_into(320));
                            }
                            if current() {
                                loaded.rows =
                                    item.metadata(media_kind(&ext), current).display_rows();
                            }
                        }
                    }
                    if current() {
                        if let Ok(mut out) = r.lock() {
                            *out = Some((request.generation, loaded));
                        }
                        notify();
                    }
                }
            });
            Self {
                title: UiText::new(15, 700),
                body: UiText::new(12, 400),
                banner: UiText::new(13, 400),
                heading: UiText::new(13, 600),
                key: None,
                loaded: None,
                share_rect: None,
                props_rect: None,
                hovered: None,
                generation,
                slot,
                result,
            }
        }

        pub fn hit_test(&self, rx: i32, ry: i32) -> Option<DetailsAction> {
            if self.share_rect.is_some_and(|r| rect_contains(r, rx, ry)) {
                Some(DetailsAction::Share)
            } else if self.props_rect.is_some_and(|r| rect_contains(r, rx, ry)) {
                Some(DetailsAction::Properties)
            } else {
                None
            }
        }

        pub fn set_hover(&mut self, rx: i32, ry: i32) -> bool {
            let next = self.hit_test(rx, ry);
            let changed = next != self.hovered;
            self.hovered = next;
            changed
        }

        pub fn clear_hover(&mut self) -> bool {
            self.hovered.take().is_some()
        }

        pub fn cancel(&mut self) {
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.key = None;
            self.loaded = None;
            self.share_rect = None;
            self.props_rect = None;
            self.hovered = None;
            if let Ok(mut slot) = self.slot.0.lock() {
                slot.request = None;
            }
        }

        fn sync(&mut self, target: &PreviewTarget, folder_path: &str) {
            let key = match target {
                PreviewTarget::Single(m) => Some(RequestKey::File {
                    path: m.path.clone(),
                    modified: m.modified,
                    size: m.size,
                }),
                PreviewTarget::Empty { .. } if !folder_path.is_empty() => {
                    Some(RequestKey::EmptyFolder(folder_path.to_string()))
                }
                _ => None,
            };
            if self.key != key {
                self.cancel();
                self.key = key;
                if let Some(req_key) = &self.key {
                    let (path, folder_hero) = match req_key {
                        RequestKey::File { path, .. } => (path.clone(), false),
                        RequestKey::EmptyFolder(path) => (path.clone(), true),
                    };
                    let generation = self.generation.load(Ordering::Relaxed);
                    if let Ok(mut slot) = self.slot.0.lock() {
                        slot.request = Some(Request {
                            generation,
                            path,
                            folder_hero,
                        });
                        self.slot.1.notify_one();
                    }
                }
            }
            if let Ok(mut out) = self.result.lock()
                && let Some((generation, loaded)) = out.take()
                && generation == self.generation.load(Ordering::Relaxed)
            {
                self.loaded = Some(loaded);
            }
        }

        fn draw_info_banner(&self, canvas: &mut Canvas, x: i32, y: i32, room: i32) {
            let banner_h = 45;
            crate::hover::draw::rounded_field_bordered(
                canvas,
                (x, y, x + room, y + banner_h),
                BG,
                PILL_BORDER,
                BG,
            );
            // Crisp 15x15 circular (i) badge matching stock Win11 26300 Details banner.
            let cx = x + 20;
            let cy = y + 22;
            for dy in -7i32..=7 {
                for dx in -7i32..=7 {
                    let d2 = dx * dx + dy * dy;
                    if d2 <= 49 {
                        canvas.fill_rect(cx + dx, cy + dy, 1, 1, 0xe8e8e8);
                    }
                }
            }
            canvas.fill_rect(cx - 1, cy - 4, 2, 2, BG);
            canvas.fill_rect(cx - 1, cy - 1, 2, 5, BG);
            let msg = self.banner.fit(MULTI_BANNER, (room - 52).max(0));
            self.banner.draw(canvas, x + 41, y + 14, &msg, 0xffffff);
        }

        fn draw_multi_hero(canvas: &mut Canvas, (left, top, right, hero_h): (i32, i32, i32, i32)) {
            let cx = left + (right - left) / 2;
            let cy = top + hero_h / 2;
            // Stacked blue cards matching Stock Win11 26300 multi-selection hero (78x96).
            let cards = [
                (-8, -14, 54, 70, 0x0c4f8a),
                (-3, -7, 56, 72, 0x1878c9),
                (2, 0, 58, 74, 0x35a7f0),
            ];
            for (ox, oy, w, h, col) in cards {
                let x0 = cx - w / 2 + ox;
                let y0 = cy - h / 2 + oy;
                crate::hover::draw::rounded_rect(canvas, (x0, y0, x0 + w, y0 + h), col, HERO_BG);
            }
        }

        fn draw_hero_image(
            canvas: &mut Canvas,
            image: &ThumbBitmap,
            (left, top, right, hero_h): (i32, i32, i32, i32),
            max_side: i32,
            vertical_pad: i32,
        ) {
            let pane_w = (right - left).max(0);
            let max_w = (pane_w - 24).clamp(16, max_side);
            let max_h = (hero_h - 1 - vertical_pad).clamp(16, max_side);
            let scale = (max_w as f32 / image.w.max(1) as f32)
                .min(max_h as f32 / image.h.max(1) as f32)
                .min(1.0);
            let dw = ((image.w as f32 * scale).ceil() as i32).max(1);
            let dh = ((image.h as f32 * scale).ceil() as i32).max(1);
            let scaled = if dw != image.w || dh != image.h {
                Some(image.scaled_into(dw.max(dh)))
            } else {
                None
            };
            let bmp = scaled.as_ref().unwrap_or(image);
            let ix = left + 1 + (pane_w - 1 - bmp.w + 1) / 2;
            let iy = top + 1 + (hero_h - 1 - bmp.h) / 2;
            crate::view_modes::render::blit_thumb(
                canvas,
                bmp,
                ix,
                iy,
                (left + 1, top + 1, right, top + hero_h),
                false,
                crate::frame::CONTENT_X,
            );
        }

        pub fn paint(
            &mut self,
            canvas: &mut Canvas,
            rect: (i32, i32, i32, i32),
            target: PreviewTarget,
            folder_path: &str,
            folder_icon: Option<reforge_shell::Icon>,
        ) {
            self.sync(&target, folder_path);
            self.share_rect = None;
            self.props_rect = None;
            let (left, top, right, bottom) = rect;
            let pane_w = (right - left).max(0);
            let pane_h = (bottom - top).max(0);
            if pane_w <= 1 || pane_h <= 0 {
                return;
            }
            // Match stock Details pane: #222222 hero band on top, #191919 body below, #2b2b2b
            // vertical divider at the left edge.
            let hero_h = pane_h.clamp(0, HERO_MAX_H);
            canvas.fill_rect(left, top, pane_w, hero_h, HERO_BG);
            if pane_h > hero_h {
                canvas.fill_rect(left, top + hero_h, pane_w, pane_h - hero_h, BG);
            }
            canvas.fill_rect(left, top, 1, pane_h, DIVIDER);

            let x = left + PAD_X;
            let room = (pane_w - PAD_X - PAD_R).max(0);
            if room <= 0 {
                return;
            }

            // Hero preview image or icon.
            match &target {
                PreviewTarget::Single(m) => {
                    if let Some(image) = self.loaded.as_ref().and_then(|l| l.image.as_ref()) {
                        let is_icon = image.source == reforge_shell::thumbnails::ImageSource::Icon;
                        let (max_side, vpad) = if is_icon { (94, 16) } else { (320, 0) };
                        Self::draw_hero_image(
                            canvas,
                            image,
                            (left, top, right, hero_h),
                            max_side,
                            vpad,
                        );
                    } else if let Some(icon) = &m.icon
                        && hero_h >= 40
                    {
                        reforge_shell::draw_sized_icon(
                            icon,
                            canvas.hdc(),
                            left + (pane_w - 84) / 2,
                            top + (hero_h - 84) / 2,
                            84,
                            false,
                        );
                    }
                }
                PreviewTarget::Empty { .. } => {
                    if let Some(image) = self.loaded.as_ref().and_then(|l| l.image.as_ref()) {
                        Self::draw_hero_image(canvas, image, (left, top, right, hero_h), 96, 16);
                    } else if hero_h >= 72
                        && let Some(icon) = folder_icon.as_ref()
                    {
                        reforge_shell::draw_sized_icon(
                            icon,
                            canvas.hdc(),
                            left + (pane_w - 86) / 2,
                            top + (hero_h - 86) / 2,
                            86,
                            false,
                        );
                    }
                }
                PreviewTarget::Multi { .. } => {
                    if hero_h >= 96 {
                        Self::draw_multi_hero(canvas, (left, top, right, hero_h));
                    }
                }
            }

            let mut y = top + hero_h + 24;
            if y >= bottom {
                return;
            }

            match &target {
                PreviewTarget::Empty {
                    folder_name,
                    total_items,
                } => {
                    let heading = format!("{folder_name} ({total_items} Elemente)");
                    let heading = self.title.fit(&heading, room);
                    if y + 20 < bottom {
                        self.title.draw(canvas, x, y + 3, &heading, 0xffffff);
                    }
                    y += 40;
                    if y + 45 < bottom {
                        self.draw_info_banner(canvas, x, y, room);
                    }
                }
                PreviewTarget::Multi { count, .. } => {
                    let title = format!("{count} Elemente ausgewählt");
                    let title = self.title.fit(&title, room);
                    if y + 20 < bottom {
                        self.title.draw(canvas, x, y + 3, &title, 0xffffff);
                    }
                    y += 40;
                    if y + 45 < bottom {
                        self.draw_info_banner(canvas, x, y, room);
                    }
                }
                PreviewTarget::Single(m) => {
                    let mut name_x = x;
                    if let Some(icon) = &m.icon
                        && y + 29 < bottom
                    {
                        reforge_shell::draw_sized_icon(icon, canvas.hdc(), x - 1, y - 1, 30, false);
                        name_x = x + 40;
                    }
                    let title = self.title.fit(&m.name, (x + room - name_x).max(0));
                    if y + 20 < bottom {
                        self.title.draw(canvas, name_x, y + 3, &title, 0xffffff);
                    }
                    y += 44;

                    // Interactive "Teilen" pill matching stock spacing and icon (80x29).
                    let btn_h = 29;
                    let share_w = 80.min(room);
                    if y + btn_h < bottom && share_w >= 64 {
                        let rc = (x, y, x + share_w, y + btn_h);
                        let hovered = self.hovered == Some(DetailsAction::Share);
                        crate::hover::draw::rounded_field_bordered(
                            canvas,
                            rc,
                            if hovered { PILL_HOVER_BG } else { PILL_BG },
                            if hovered {
                                PILL_HOVER_BORDER
                            } else {
                                PILL_BORDER
                            },
                            BG,
                        );
                        if !hovered {
                            canvas.fill_rect(x + 4, y, share_w - 8, 1, PILL_TOP_BORDER);
                        }
                        draw_ctx_sprite(canvas, CtxIcon::Share, x + 11, y + 6);
                        self.body
                            .draw(canvas, x + 36, y + 6, "Teilen", PILL_TEXT_COLOR);
                        self.share_rect = Some(rc);
                    }
                    y += btn_h + 32;

                    if y + 18 < bottom {
                        self.heading.draw(canvas, x, y, "Details", 0xffffff);
                    }
                    y += 28;

                    let kind = self
                        .loaded
                        .as_ref()
                        .map(|l| l.type_name.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&m.type_name);
                    let mut rows = vec![("Typ".into(), kind.into())];
                    if !m.is_dir {
                        rows.push(("Größe".into(), reforge_shell::size(m.size)));
                    }
                    let location = std::path::Path::new(&m.path)
                        .parent()
                        .and_then(|p| p.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(folder_path);
                    rows.push(("Dateispeicherort".into(), location.into()));
                    rows.push((
                        "Änderungsdatum".into(),
                        reforge_shell::date_time(m.modified),
                    ));
                    if let Some(loaded) = &self.loaded {
                        for (k, v) in &loaded.rows {
                            if !matches!(
                                k.as_str(),
                                "Typ"
                                    | "Größe"
                                    | "Dateispeicherort"
                                    | "Änderungsdatum"
                                    | "Erstelldatum"
                            ) {
                                rows.push((k.clone(), v.clone()));
                            }
                        }
                    }

                    for (key, value) in rows {
                        if y + 18 >= bottom {
                            break;
                        }
                        self.body.draw(canvas, x, y, &key, KEY_COLOR);
                        let key_w = self.body.width(&key) + 16;
                        let val_room = (room - key_w).max(24);
                        let fitted = self.body.fit(&value, val_room);
                        let val_w = self.body.width(&fitted);
                        self.body.draw(
                            canvas,
                            (x + room - val_w).max(x + key_w),
                            y,
                            &fitted,
                            VAL_COLOR,
                        );
                        y += 22;
                    }

                    y += 13;
                    let props_w = 124.min(room);
                    if y + btn_h < bottom && props_w >= 96 {
                        let rc = (x, y, x + props_w, y + btn_h);
                        let hovered = self.hovered == Some(DetailsAction::Properties);
                        crate::hover::draw::rounded_field_bordered(
                            canvas,
                            rc,
                            if hovered { PILL_HOVER_BG } else { PILL_BG },
                            if hovered {
                                PILL_HOVER_BORDER
                            } else {
                                PILL_BORDER
                            },
                            BG,
                        );
                        if !hovered {
                            canvas.fill_rect(x + 4, y, props_w - 8, 1, PILL_TOP_BORDER);
                        }
                        draw_ctx_sprite(canvas, CtxIcon::Properties, x + 10, y + 6);
                        self.body
                            .draw(canvas, x + 36, y + 6, "Eigenschaften", PILL_TEXT_COLOR);
                        self.props_rect = Some(rc);
                    }
                }
            }
        }
    }
    impl Drop for DetailsPane {
        fn drop(&mut self) {
            self.generation.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut slot) = self.slot.0.lock() {
                slot.closed = true;
                slot.request = None;
                self.slot.1.notify_one();
            }
        }
    }
}
