//! The View menu's icons, drawn as vectors the way stock Explorer draws them.
//!
//! Stock does not use Segoe Fluent Icons glyphs for these (the font has no matching shapes, see
//! `spikes/glyph-match`): they are two-tone vector art, an `#e0dfdf` outline with an accent blue
//! part for the pane icons. Each icon here is a few primitives whose numbers were fitted to the
//! stock pixels of a real capture (`references/explorer/stock-menu-icons-dark-de.png`) and are
//! rasterized with 8x8 supersampling. Three icons keep a real font glyph for their outline because
//! the font has that exact shape (page, eye, folder). All coordinates are in the 16 x 16 icon box.
//! The tests compare every icon with the stock pixels.

use std::sync::OnceLock;

mod ctx_baked;

/// An icon of the stock context menus (see `ctx_baked`): full colour pixels, not shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CtxIcon {
    OpenDoc,
    OpenWith,
    CopyPath,
    Compress,
    Favorite,
    Properties,
    Extensions,
    Customize,
    OpenFolder,
    NewTab,
    NewWindow,
    Pin,
    PinStart,
    Unpin,
    OpenImage,
    Wallpaper,
    OpenZip,
    Extract,
    OpenLink,
    OpenLocation,
    View,
    Sort,
    Group,
    Refresh,
    Undo,
    New,
    Cut,
    Copy,
    Rename,
    Share,
    Delete,
    SelectAll,
    SelectNone,
    InvertSelection,
    Options,
    Format,
    BitLocker,
    Paste,
    NetworkAddress,
    RotateLeft,
    RotateRight,
    GroupCollapse,
    GroupExpand,
    GroupExpandAll,
    GroupCollapseAll,
}

impl CtxIcon {
    /// The 16 x 16 pixels, `0` where the menu surface shows through.
    pub fn pixels(self) -> &'static [u32; 256] {
        use ctx_baked as b;
        match self {
            CtxIcon::OpenDoc => &b::OPEN_DOC,
            CtxIcon::OpenWith => &b::OPEN_WITH,
            CtxIcon::CopyPath => &b::COPY_PATH,
            CtxIcon::Compress => &b::COMPRESS,
            CtxIcon::Favorite => &b::FAVORITE,
            CtxIcon::Properties => &b::PROPERTIES,
            CtxIcon::Extensions => &b::EXTENSIONS,
            CtxIcon::Customize => &b::CUSTOMIZE,
            CtxIcon::OpenFolder => &b::OPEN_FOLDER,
            CtxIcon::NewTab => &b::NEW_TAB,
            CtxIcon::NewWindow => &b::NEW_WINDOW,
            CtxIcon::Pin => &b::PIN,
            CtxIcon::PinStart => &b::PIN_START,
            CtxIcon::Unpin => &b::UNPIN,
            CtxIcon::OpenImage => &b::OPEN_IMAGE,
            CtxIcon::Wallpaper => &b::WALLPAPER,
            CtxIcon::OpenZip => &b::OPEN_ZIP,
            CtxIcon::Extract => &b::EXTRACT,
            CtxIcon::OpenLink => &b::OPEN_LINK,
            CtxIcon::OpenLocation => &b::OPEN_LOCATION,
            CtxIcon::View => &b::VIEW,
            CtxIcon::Sort => &b::SORT,
            CtxIcon::Group => &b::GROUP,
            CtxIcon::Refresh => &b::REFRESH,
            CtxIcon::Undo => &b::UNDO,
            CtxIcon::New => &b::NEW,
            CtxIcon::Cut => &b::CUT,
            CtxIcon::Copy => &b::COPY,
            CtxIcon::Rename => &b::RENAME,
            CtxIcon::Share => &b::SHARE,
            CtxIcon::Delete => &b::DELETE,
            CtxIcon::SelectAll => &b::SELECT_ALL,
            CtxIcon::SelectNone => &b::SELECT_NONE,
            CtxIcon::InvertSelection => &b::INVERT_SELECTION,
            CtxIcon::Options => &b::OPTIONS,
            CtxIcon::Format => &b::FORMAT,
            CtxIcon::BitLocker => &b::BITLOCKER,
            CtxIcon::Paste => &b::PASTE,
            CtxIcon::NetworkAddress => &b::NETWORK_ADDRESS,
            CtxIcon::RotateLeft => &b::ROTATE_LEFT,
            CtxIcon::RotateRight => &b::ROTATE_RIGHT,
            CtxIcon::GroupCollapse => &b::GROUP_COLLAPSE,
            CtxIcon::GroupExpand => &b::GROUP_EXPAND,
            CtxIcon::GroupExpandAll => &b::GROUP_EXPAND_ALL,
            CtxIcon::GroupCollapseAll => &b::GROUP_COLLAPSE_ALL,
        }
    }
}

pub const SIZE: usize = 16;
/// Shapes may reach this far past the 16 x 16 box on every side (the compact icon's arrow does).
pub const PAD: usize = 2;
/// Side of the coverage grids: the box plus the padding on both sides.
pub const DIM: usize = SIZE + 2 * PAD;
/// Outline colour of stock's menu icons.
pub const OUTLINE: u32 = 0xe0dfdf;
/// Accent layer: the second accent shade of Windows' default blue palette, as stock draws it.
pub const ACCENT: u32 = 0x4cc2ff;
/// Check mark on the accent filled box.
pub const ON_ACCENT: u32 = 0x020608;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuIcon {
    ExtraLarge,
    Large,
    Medium,
    Small,
    List,
    Details,
    Tiles,
    Content,
    DetailsPane,
    PreviewPane,
    NavigationPane,
    CompactView,
    ItemCheckBoxes,
    FileExtensions,
    HiddenItems,
    SearchAllFolders,
    SearchCurrentFolder,
    SearchDate,
    SearchKind,
    SearchSize,
    SearchSystemFiles,
    SearchZip,
    SearchContents,
    SearchIndexed,
    /// An icon of the stock context menus, drawn as baked pixels.
    Ctx(CtxIcon),
}

/// The icons of the search options menu: baked from a stock capture, not fitted shapes.
pub const SEARCH_ICONS: [MenuIcon; 9] = [
    MenuIcon::SearchAllFolders,
    MenuIcon::SearchCurrentFolder,
    MenuIcon::SearchDate,
    MenuIcon::SearchKind,
    MenuIcon::SearchSize,
    MenuIcon::SearchSystemFiles,
    MenuIcon::SearchZip,
    MenuIcon::SearchContents,
    MenuIcon::SearchIndexed,
];

mod baked;

pub const ALL: [MenuIcon; 15] = [
    MenuIcon::ExtraLarge,
    MenuIcon::Large,
    MenuIcon::Medium,
    MenuIcon::Small,
    MenuIcon::List,
    MenuIcon::Details,
    MenuIcon::Tiles,
    MenuIcon::Content,
    MenuIcon::DetailsPane,
    MenuIcon::PreviewPane,
    MenuIcon::NavigationPane,
    MenuIcon::CompactView,
    MenuIcon::ItemCheckBoxes,
    MenuIcon::FileExtensions,
    MenuIcon::HiddenItems,
];

/// A font glyph drawn as the outline layer, at 16 px with its top-left `(dx, dy)` into the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphLayer {
    pub glyph: char,
    pub dx: i32,
    pub dy: i32,
}

/// A rasterized layer: coverage per pixel of the padded box (`DIM` x `DIM`, box pixel `(0, 0)` at
/// `(PAD, PAD)`) and the colour it is drawn in.
pub struct ShapeLayer {
    pub color: u32,
    pub coverage: [u8; DIM * DIM],
}

/// Everything needed to draw one icon: an optional font outline first, then shape layers in order.
pub struct Rendered {
    pub glyph: Option<GlyphLayer>,
    pub layers: Vec<ShapeLayer>,
}

#[derive(Clone, Copy)]
enum Shape {
    /// Rounded rectangle outline `(l, t, r, b, radius)`, 1 px wide, optionally cut to `x` in range.
    Stroke(f32, f32, f32, f32, f32, Option<(f32, f32)>),
    /// Filled rounded rectangle.
    Fill(f32, f32, f32, f32, f32),
    /// Axis aligned filled rectangle.
    Rect(f32, f32, f32, f32),
    /// A line through `a`, `b`, `c` of the given width, round capped.
    Poly([(f32, f32); 3], f32),
}

fn inside_rrect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, rad: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    let rad = rad.max(0.0).min((r - l) / 2.0).min((b - t) / 2.0);
    let cx = x.clamp(l + rad, r - rad);
    let cy = y.clamp(t + rad, b - rad);
    (x - cx).hypot(y - cy) <= rad + 1e-6
}

impl Shape {
    fn contains(self, x: f32, y: f32) -> bool {
        match self {
            Shape::Stroke(l, t, r, b, rad, clip) => {
                if clip.is_some_and(|(lo, hi)| x < lo || x > hi) {
                    return false;
                }
                inside_rrect(x, y, l, t, r, b, rad)
                    && !inside_rrect(
                        x,
                        y,
                        l + 1.0,
                        t + 1.0,
                        r - 1.0,
                        b - 1.0,
                        (rad - 1.0).max(0.0),
                    )
            }
            Shape::Fill(l, t, r, b, rad) => inside_rrect(x, y, l, t, r, b, rad),
            Shape::Rect(l, t, r, b) => x >= l && x <= r && y >= t && y <= b,
            Shape::Poly(pts, width) => pts.windows(2).any(|seg| {
                let ((x0, y0), (x1, y1)) = (seg[0], seg[1]);
                let (dx, dy) = (x1 - x0, y1 - y0);
                let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (x - (x0 + t * dx)).hypot(y - (y0 + t * dy)) <= width / 2.0
            }),
        }
    }
}

const SS: usize = 8;

/// 8 x 8 supersampled coverage of the union of `shapes`.
fn rasterize(shapes: &[Shape]) -> [u8; DIM * DIM] {
    let mut out = [0u8; DIM * DIM];
    for py in 0..DIM {
        for px in 0..DIM {
            let mut hits = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 - PAD as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 - PAD as f32 + (sy as f32 + 0.5) / SS as f32;
                    if shapes.iter().any(|s| s.contains(x, y)) {
                        hits += 1;
                    }
                }
            }
            out[py * DIM + px] = ((hits * 255 + (SS * SS) as u32 / 2) / (SS * SS) as u32) as u8;
        }
    }
    out
}

fn layer(color: u32, shapes: &[Shape]) -> ShapeLayer {
    ShapeLayer {
        color,
        coverage: rasterize(shapes),
    }
}

/// Four horizontal bars `len` long starting at `x0`, one per text row (rows 4, 7, 10, 13).
fn bars(x0: f32, len: f32) -> Vec<Shape> {
    (0..4)
        .map(|i| {
            let y = 4.0 + 3.0 * i as f32;
            Shape::Rect(x0, y, x0 + len, y + 1.0)
        })
        .collect()
}

fn definition(icon: MenuIcon) -> Rendered {
    use MenuIcon::*;
    use Shape::*;
    let plain = |shapes: Vec<Shape>| Rendered {
        glyph: None,
        layers: vec![layer(OUTLINE, &shapes)],
    };
    match icon {
        ExtraLarge => plain(vec![
            Stroke(1.0, 2.05, 15.0, 14.0, 2.2, None),
            Rect(3.2, 15.0, 12.8, 16.0),
        ]),
        Large => plain(vec![
            Stroke(2.0, 3.05, 14.0, 13.0, 2.2, None),
            Rect(2.2, 14.0, 13.8, 15.0),
        ]),
        Medium => plain(vec![
            Stroke(3.0, 3.05, 13.0, 11.0, 2.2, None),
            Rect(4.2, 12.0, 11.8, 13.0),
            Rect(4.2, 14.0, 11.8, 15.0),
        ]),
        Small => plain(
            [(0.0, 0.0), (8.0, 0.0), (0.0, 8.0), (8.0, 8.0)]
                .iter()
                .map(|&(dx, dy)| Stroke(1.0 + dx, 2.0 + dy, 7.0 + dx, 8.0 + dy, 2.25, None))
                .collect(),
        ),
        List => plain(
            bars(0.4, 6.25)
                .into_iter()
                .chain(bars(9.35, 6.25))
                .collect(),
        ),
        Details => plain(bars(0.25, 15.4)),
        Tiles => plain(vec![
            Stroke(0.15, 3.0, 5.95, 7.95, 2.05, None),
            Stroke(0.15, 10.05, 5.95, 15.0, 2.05, None),
            Rect(8.25, 4.0, 15.65, 5.0),
            Rect(8.25, 11.05, 15.65, 12.05),
        ]),
        Content => plain(
            (0..3)
                .flat_map(|r| {
                    let dy = 5.0 * r as f32;
                    [
                        Stroke(0.95, 2.0 + dy, 6.0, 5.975 + dy, 1.8, None),
                        Rect(8.25, 3.0 + dy, 14.65, 4.0 + dy),
                    ]
                })
                .collect(),
        ),
        DetailsPane => Rendered {
            glyph: None,
            layers: vec![
                layer(
                    OUTLINE,
                    &[Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((-9.0, 9.0)))],
                ),
                layer(
                    ACCENT,
                    &[
                        Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((9.0, 99.0))),
                        Rect(9.0, 4.0, 10.0, 14.0),
                        Rect(11.25, 7.0, 13.75, 8.0),
                        Rect(11.25, 9.0, 13.75, 10.0),
                        Rect(11.25, 11.0, 13.75, 12.0),
                    ],
                ),
            ],
        },
        PreviewPane => Rendered {
            glyph: None,
            layers: vec![
                layer(
                    OUTLINE,
                    &[Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((-9.0, 9.0)))],
                ),
                layer(
                    ACCENT,
                    &[
                        Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((9.0, 99.0))),
                        Rect(9.0, 4.0, 10.0, 14.0),
                    ],
                ),
            ],
        },
        NavigationPane => Rendered {
            glyph: None,
            layers: vec![
                layer(
                    OUTLINE,
                    &[Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((6.75, 99.0)))],
                ),
                layer(
                    ACCENT,
                    &[
                        Stroke(0.0, 3.0, 16.0, 15.0, 3.25, Some((-9.0, 6.75))),
                        Rect(6.0, 4.0, 7.0, 14.0),
                    ],
                ),
            ],
        },
        CompactView => Rendered {
            glyph: None,
            layers: vec![
                layer(OUTLINE, &bars(9.15, 6.5)),
                layer(
                    ACCENT,
                    &[
                        Rect(3.0, 1.25, 4.0, 7.5),
                        Rect(3.0, 10.5, 4.0, 16.75),
                        Poly([(0.5, 4.5), (3.5, 7.5), (6.5, 4.5)], 0.9),
                        Poly([(0.5, 13.5), (3.5, 10.5), (6.5, 13.5)], 0.9),
                    ],
                ),
            ],
        },
        // The folder outline is the font's glyph; the accent box and its check are drawn over it.
        ItemCheckBoxes => Rendered {
            glyph: Some(GlyphLayer {
                glyph: '\u{F89A}',
                dx: 0,
                dy: 0,
            }),
            layers: vec![
                layer(ACCENT, &[Fill(6.95, 6.975, 16.025, 15.975, 1.8)]),
                layer(
                    ON_ACCENT,
                    &[Poly([(9.025, 12.0), (10.5, 13.525), (13.975, 10.0)], 1.1)],
                ),
            ],
        },
        FileExtensions => Rendered {
            glyph: Some(GlyphLayer {
                glyph: '\u{E7C3}',
                dx: 0,
                dy: 1,
            }),
            layers: vec![layer(
                ACCENT,
                &[
                    Rect(4.25, 7.0, 6.65, 8.0),
                    Rect(4.25, 14.0, 6.65, 15.0),
                    Rect(5.0, 7.0, 6.0, 15.0),
                ],
            )],
        },
        HiddenItems => Rendered {
            glyph: Some(GlyphLayer {
                glyph: '\u{E890}',
                dx: 0,
                dy: 1,
            }),
            layers: Vec::new(),
        },
        // Baked icons never reach `definition`: `rendered` answers them from `baked`.
        _ => baked(icon),
    }
}

/// A layer from a baked mask that already covers the padded grid.
fn baked_layer(color: u32, mask: &[u8; DIM * DIM]) -> ShapeLayer {
    ShapeLayer {
        color,
        coverage: *mask,
    }
}

fn baked(icon: MenuIcon) -> Rendered {
    use baked::*;
    let (outline, accent) = match icon {
        MenuIcon::SearchAllFolders => (&ALLE_OUTLINE, &ALLE_ACCENT),
        MenuIcon::SearchCurrentFolder => (&AKTUELL_OUTLINE, &AKTUELL_ACCENT),
        MenuIcon::SearchDate => (&DATUM_OUTLINE, &DATUM_ACCENT),
        MenuIcon::SearchKind => (&ART_OUTLINE, &ART_ACCENT),
        MenuIcon::SearchSize => (&GROESSE_OUTLINE, &GROESSE_ACCENT),
        MenuIcon::SearchSystemFiles => (&SYSTEM_OUTLINE, &SYSTEM_ACCENT),
        MenuIcon::SearchZip => (&ZIP_OUTLINE, &ZIP_ACCENT),
        MenuIcon::SearchContents => (&INHALT_OUTLINE, &INHALT_ACCENT),
        _ => (&INDIZ_OUTLINE, &INDIZ_ACCENT),
    };
    let mut layers = vec![baked_layer(OUTLINE, outline)];
    if accent.iter().any(|&v| v != 0) {
        layers.push(baked_layer(ACCENT, accent));
    }
    Rendered {
        glyph: None,
        layers,
    }
}

/// The rasterized icon, computed once.
pub fn rendered(icon: MenuIcon) -> &'static Rendered {
    if let Some(at) = SEARCH_ICONS.iter().position(|&i| i == icon) {
        static BAKED: OnceLock<Vec<Rendered>> = OnceLock::new();
        return &BAKED.get_or_init(|| SEARCH_ICONS.iter().map(|&i| baked(i)).collect())[at];
    }
    static CACHE: OnceLock<Vec<Rendered>> = OnceLock::new();
    let all = CACHE.get_or_init(|| ALL.iter().map(|&i| definition(i)).collect());
    &all[ALL.iter().position(|&i| i == icon).unwrap_or(0)]
}

#[cfg(test)]
mod tests;
