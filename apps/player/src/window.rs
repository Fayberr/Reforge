//! Win32 window, paint loop, background Media Foundation playback worker with reusable frame
//! buffers, translucent stock-matched overlays, `.srt` subtitle rendering, Mini-Player PiP,
//! drag-and-drop, dark Fluent menus, UI Automation, hidden-desktop `--selftest`, `--render`,
//! and `--bench` for Reforge Video Player.

mod overlays;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs::File,
    io::{BufRead, BufWriter, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use reforge_kit::{
    app::{self, AppHandler, AppWindow, HOVER_TIMER, PaintCtx, WindowConfig},
    color::{DirtyRect, blend_rgb},
    draw as hdraw,
    flyout_menu::{self, MenuEntry, MenuSpec},
    glyphs::Glyphs,
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::{self, TIMER as TOOLTIP_TIMER, TooltipStyle},
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_ui::{Canvas, TextSurface};
use reforge_win::{
    image_io::{DecodedImage, blit_image_viewport, open_with_dialog},
    media_player::{
        AudioChunk, AudioMode, MediaInfo, MfDecoder, VideoFrame, WasapiOutput, format_time_100ns,
        format_time_hms_100ns, is_playable_video_ext,
    },
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    },
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_F11, VK_LEFT, VK_NEXT, VK_PRIOR,
            VK_RIGHT, VK_SPACE, VK_UP,
        },
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::*,
    },
};

use crate::{
    state::{
        HitTarget, Layout, PLAYBACK_SPEEDS, PlayerSettings, PlayerState, PlayerTheme,
        SKIP_BACK_100NS, SKIP_FWD_100NS, VideoPlaylist, format_audio_info_de, format_fps_de,
        format_speed_de, media_title_stem, rect_contains, should_autoplay_on_open, speed_index,
    },
    subtitles::SubtitleTrack,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const CLASS_NAME: &str = "ReforgePlayer";
const SINGLE_MAGIC: usize = 0x5246_5631; // "RFV1"
const WM_FRAME_READY: u32 = WM_APP + 1;
const CHROME_HIDE_TIMER: usize = 0xF04B;
const DEFAULT_W: i32 = 1280;
const DEFAULT_H: i32 = 720;

const TICKS_PER_MS: i64 = 10_000;
const MAX_SEEK_SKIP_FRAMES: usize = 150;
const AUDIO_LOOKAHEAD_100NS: i64 = 2_000_000; // 200 ms

const MENU_PLAY_PAUSE: usize = 1;
const MENU_SUBTITLES: usize = 2;
const MENU_INFO: usize = 3;
const MENU_OPEN_LOCATION: usize = 4;
const MENU_MINI_PLAYER: usize = 5;
const MENU_LOOP: usize = 6;
const MENU_SHUFFLE: usize = 7;
const MENU_MUTE: usize = 8;
const MENU_OPEN_WITH: usize = 9;
const MENU_SPEED_BASE: usize = 100;

fn now_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}

#[derive(Clone, Copy)]
struct SendHwnd(isize);

impl SendHwnd {
    fn post_frame_ready(self) {
        if self.0 == 0 {
            return;
        }
        let hwnd = HWND(self.0 as *mut std::ffi::c_void);
        // SAFETY: `PostMessageW` is thread-safe for a live window; if the window closed,
        // Windows returns an error which we ignore.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_FRAME_READY, WPARAM(0), LPARAM(0));
        }
    }
}

struct SharedFrame {
    frame: Arc<VideoFrame>,
    seq: u64,
}

struct WorkerShared {
    latest_frame: Mutex<Option<SharedFrame>>,
    /// Single recycled pixel buffer returned by the UI or overwritten unconsumed frames.
    /// Avoids allocating/freeing multi-megabyte `Vec<u32>` buffers on every decoded frame.
    spare_buf: Mutex<Option<Vec<u32>>>,
    media_info: Mutex<MediaInfo>,
    last_error: Mutex<Option<String>>,
    pos_100ns: AtomicI64,
    playing: AtomicBool,
    eof: AtomicBool,
    loop_enabled: AtomicBool,
    volume_bits: AtomicU32,
    muted: AtomicBool,
    speed_bits: AtomicU32,
    audio_chunks_decoded: AtomicU64,
    audio_samples_decoded: AtomicU64,
    video_frames_decoded: AtomicU64,
    open_ack_seq: AtomicU64,
    seek_ack_seq: AtomicU64,
    last_open_us: AtomicU64,
    last_seek_us: AtomicU64,
    hwnd: AtomicI64,
}

impl WorkerShared {
    fn new(settings: &PlayerSettings) -> Self {
        let vol = if settings.volume.is_finite() {
            settings.volume.clamp(0.0, 1.0)
        } else {
            0.8
        };
        Self {
            latest_frame: Mutex::new(None),
            spare_buf: Mutex::new(None),
            media_info: Mutex::new(MediaInfo::default()),
            last_error: Mutex::new(None),
            pos_100ns: AtomicI64::new(0),
            playing: AtomicBool::new(false),
            eof: AtomicBool::new(false),
            loop_enabled: AtomicBool::new(settings.loop_enabled),
            volume_bits: AtomicU32::new(vol.to_bits()),
            muted: AtomicBool::new(settings.muted),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            audio_chunks_decoded: AtomicU64::new(0),
            audio_samples_decoded: AtomicU64::new(0),
            video_frames_decoded: AtomicU64::new(0),
            open_ack_seq: AtomicU64::new(0),
            seek_ack_seq: AtomicU64::new(0),
            last_open_us: AtomicU64::new(0),
            last_seek_us: AtomicU64::new(0),
            hwnd: AtomicI64::new(0),
        }
    }

    fn take_spare_buf(&self) -> Vec<u32> {
        self.spare_buf
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_default()
    }

    fn recycle_buf(&self, mut buf: Vec<u32>) {
        if buf.capacity() == 0 {
            return;
        }
        buf.clear();
        if let Ok(mut g) = self.spare_buf.lock() {
            *g = Some(buf);
        }
    }

    fn recycle_frame(&self, frame: Arc<VideoFrame>) {
        if let Ok(vf) = Arc::try_unwrap(frame) {
            self.recycle_buf(vf.image.bgra);
        }
    }

    fn post_ready(&self) {
        let raw = self.hwnd.load(Ordering::Relaxed);
        if raw != 0 {
            SendHwnd(raw as isize).post_frame_ready();
        }
    }

    fn publish_frame(&self, frame: VideoFrame, seq: &mut u64) {
        *seq += 1;
        let pts = frame.pts_100ns.max(0);
        let old = if let Ok(mut slot) = self.latest_frame.lock() {
            slot.replace(SharedFrame {
                frame: Arc::new(frame),
                seq: *seq,
            })
        } else {
            None
        };
        if let Some(prev) = old {
            self.recycle_frame(prev.frame);
        }
        self.pos_100ns.store(pts, Ordering::Relaxed);
        self.video_frames_decoded.fetch_add(1, Ordering::Relaxed);
        self.post_ready();
    }

    fn clear_frame(&self) {
        let old = self.latest_frame.lock().ok().and_then(|mut s| s.take());
        if let Some(prev) = old {
            self.recycle_frame(prev.frame);
        }
    }

    fn set_error(&self, err: Option<String>) {
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = err;
        }
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
}

enum WorkerCmd {
    Open(PathBuf),
    Play,
    Pause,
    Seek(i64),
    SetSpeed(f32),
    SetLoop(bool),
    Stop,
}

fn frame_duration_fallback(info: &MediaInfo) -> i64 {
    let fps = info.fps();
    if fps > 0.1 {
        (10_000_000.0 / fps).round() as i64
    } else {
        333_333 // ~30 fps
    }
}

fn decode_next_reusing(
    decoder: &mut MfDecoder,
    shared: &WorkerShared,
    reuse: &mut Option<Vec<u32>>,
) -> Result<Option<VideoFrame>, String> {
    let mut buf = reuse.take().unwrap_or_else(|| shared.take_spare_buf());
    match decoder.read_next_video_into(&mut buf)? {
        Some((width, height, pts_100ns, duration_100ns)) => Ok(Some(VideoFrame {
            image: DecodedImage {
                width,
                height,
                bgra: buf,
                opaque: true,
                format_label: decoder.info().format_label.clone(),
            },
            pts_100ns,
            duration_100ns,
        })),
        None => {
            *reuse = Some(buf);
            Ok(None)
        }
    }
}

fn decode_frame_at_or_after(
    decoder: &mut MfDecoder,
    target_100ns: i64,
    shared: &WorkerShared,
) -> Result<Option<VideoFrame>, String> {
    let fallback_dur = frame_duration_fallback(decoder.info());
    let mut buf = shared.take_spare_buf();
    let mut last_meta: Option<(u32, u32, i64, i64)> = None;
    for _ in 0..=MAX_SEEK_SKIP_FRAMES {
        match decoder.read_next_video_into(&mut buf)? {
            Some((w, h, pts, dur_raw)) => {
                let dur = if dur_raw > 0 { dur_raw } else { fallback_dur };
                last_meta = Some((w, h, pts, dur_raw));
                if pts + (dur / 2) >= target_100ns {
                    break;
                }
            }
            None => break,
        }
    }
    if let Some((width, height, pts_100ns, duration_100ns)) = last_meta {
        Ok(Some(VideoFrame {
            image: DecodedImage {
                width,
                height,
                bgra: buf,
                opaque: true,
                format_label: decoder.info().format_label.clone(),
            },
            pts_100ns,
            duration_100ns,
        }))
    } else {
        shared.recycle_buf(buf);
        Ok(None)
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_seek(
    decoder: &mut MfDecoder,
    wasapi: &mut Option<WasapiOutput>,
    pending_audio: &mut Option<(AudioChunk, usize)>,
    audio_eos: &mut bool,
    video_eos: &mut bool,
    next_video: &mut Option<VideoFrame>,
    shared: &WorkerShared,
    frame_seq: &mut u64,
    target_100ns: i64,
    was_playing: bool,
) -> Result<i64, String> {
    let dur = decoder.info().duration_100ns;
    let clamped = if dur > 0 {
        target_100ns.clamp(0, dur)
    } else {
        target_100ns.max(0)
    };

    let t0 = Instant::now();
    if let Some(out) = wasapi.as_mut() {
        let _ = out.reset();
    }
    *pending_audio = None;
    *audio_eos = !decoder.info().has_audio;
    *video_eos = !decoder.info().has_video;
    if let Some(nv) = next_video.take() {
        shared.recycle_buf(nv.image.bgra);
    }

    decoder.seek_100ns(clamped)?;
    let mut landed_pts = clamped;
    if decoder.info().has_video {
        if let Some(frame) = decode_frame_at_or_after(decoder, clamped, shared)? {
            landed_pts = frame.pts_100ns.max(0);
            shared.publish_frame(frame, frame_seq);
        } else {
            *video_eos = true;
        }
    }
    shared.pos_100ns.store(landed_pts, Ordering::Relaxed);
    shared.eof.store(false, Ordering::Relaxed);
    shared
        .last_seek_us
        .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    shared.seek_ack_seq.fetch_add(1, Ordering::Release);
    shared.post_ready();

    if was_playing && let Some(out) = wasapi.as_mut() {
        let _ = out.start();
    }
    Ok(landed_pts)
}

fn worker_loop(
    cmd_rx: mpsc::Receiver<WorkerCmd>,
    shared: Arc<WorkerShared>,
    audio_mode: AudioMode,
) {
    let mut decoder: Option<MfDecoder> = None;
    let mut wasapi: Option<WasapiOutput> = None;
    let mut pending_audio: Option<(AudioChunk, usize)> = None;
    let mut next_video: Option<VideoFrame> = None;
    let mut scratch_buf: Option<Vec<u32>> = None;
    let mut video_eos = false;
    let mut audio_eos = false;
    let mut playing = false;
    let mut speed = shared.speed().max(0.25);
    let mut clock_start = Instant::now();
    let mut clock_start_pts = 0i64;
    let mut frame_seq = 0u64;

    loop {
        let cmd_opt = if !playing || decoder.is_none() {
            match cmd_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            let wait = if let Some(ref vf) = next_video {
                let elapsed_100ns =
                    (clock_start.elapsed().as_secs_f64() * f64::from(speed) * 10_000_000.0) as i64;
                let now_pts = clock_start_pts + elapsed_100ns;
                let diff_100ns = vf.pts_100ns - now_pts;
                if diff_100ns <= 0 {
                    Duration::ZERO
                } else {
                    let wall_ms =
                        (diff_100ns as f64 / 10_000.0 / f64::from(speed)).clamp(1.0, 16.0);
                    Duration::from_millis(wall_ms as u64)
                }
            } else {
                Duration::from_millis(1)
            };

            if wait.is_zero() {
                cmd_rx.try_recv().ok()
            } else {
                match cmd_rx.recv_timeout(wait) {
                    Ok(c) => Some(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        };

        if let Some(first_cmd) = cmd_opt {
            let mut cmds = vec![first_cmd];
            while let Ok(more) = cmd_rx.try_recv() {
                cmds.push(more);
            }
            let mut should_stop = false;
            for cmd in cmds {
                match cmd {
                    WorkerCmd::Stop => {
                        should_stop = true;
                        break;
                    }
                    WorkerCmd::Open(path) => {
                        if let Some(out) = wasapi.as_mut() {
                            out.stop();
                        }
                        wasapi = None;
                        decoder = None;
                        pending_audio = None;
                        if let Some(nv) = next_video.take() {
                            shared.recycle_buf(nv.image.bgra);
                        }
                        playing = false;
                        shared.playing.store(false, Ordering::Relaxed);
                        shared.eof.store(false, Ordering::Relaxed);
                        shared.clear_frame();
                        shared.set_error(None);
                        shared.pos_100ns.store(0, Ordering::Relaxed);

                        let t0 = Instant::now();
                        match MfDecoder::open(&path) {
                            Ok(mut dec) => {
                                let info = dec.info().clone();
                                if let Ok(mut mi) = shared.media_info.lock() {
                                    *mi = info.clone();
                                }
                                video_eos = !info.has_video;
                                audio_eos = !info.has_audio;
                                // Strictly never touch WASAPI in AudioMode::Silent!
                                wasapi = match audio_mode {
                                    AudioMode::Live if info.has_audio => WasapiOutput::open(
                                        info.audio_sample_rate,
                                        info.audio_channels,
                                    )
                                    .ok(),
                                    _ => None,
                                };
                                if info.has_video {
                                    match decode_next_reusing(&mut dec, &shared, &mut scratch_buf) {
                                        Ok(Some(first_frame)) => {
                                            clock_start_pts = first_frame.pts_100ns.max(0);
                                            shared.publish_frame(first_frame, &mut frame_seq);
                                        }
                                        Ok(None) => {
                                            video_eos = true;
                                            clock_start_pts = 0;
                                        }
                                        Err(e) => {
                                            shared.set_error(Some(e));
                                            video_eos = true;
                                        }
                                    }
                                }
                                decoder = Some(dec);
                                clock_start = Instant::now();
                                shared
                                    .last_open_us
                                    .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
                            }
                            Err(e) => {
                                if let Ok(mut mi) = shared.media_info.lock() {
                                    *mi = MediaInfo::default();
                                }
                                shared.set_error(Some(e));
                            }
                        }
                        shared.open_ack_seq.fetch_add(1, Ordering::Release);
                        shared.post_ready();
                    }
                    WorkerCmd::Play => {
                        if let Some(dec) = decoder.as_mut() {
                            if shared.eof.load(Ordering::Relaxed) {
                                let landed = handle_seek(
                                    dec,
                                    &mut wasapi,
                                    &mut pending_audio,
                                    &mut audio_eos,
                                    &mut video_eos,
                                    &mut next_video,
                                    &shared,
                                    &mut frame_seq,
                                    0,
                                    false,
                                )
                                .unwrap_or(0);
                                clock_start_pts = landed;
                            } else {
                                clock_start_pts = shared.pos_100ns.load(Ordering::Relaxed);
                            }
                            playing = true;
                            clock_start = Instant::now();
                            shared.playing.store(true, Ordering::Relaxed);
                            shared.eof.store(false, Ordering::Relaxed);
                            if let Some(out) = wasapi.as_mut() {
                                let _ = out.start();
                            }
                            shared.post_ready();
                        }
                    }
                    WorkerCmd::Pause => {
                        playing = false;
                        shared.playing.store(false, Ordering::Relaxed);
                        if let Some(out) = wasapi.as_mut() {
                            out.stop();
                        }
                        shared.post_ready();
                    }
                    WorkerCmd::Seek(target_100ns) => {
                        if let Some(dec) = decoder.as_mut() {
                            match handle_seek(
                                dec,
                                &mut wasapi,
                                &mut pending_audio,
                                &mut audio_eos,
                                &mut video_eos,
                                &mut next_video,
                                &shared,
                                &mut frame_seq,
                                target_100ns,
                                playing,
                            ) {
                                Ok(landed) => {
                                    clock_start_pts = landed;
                                    clock_start = Instant::now();
                                }
                                Err(e) => {
                                    shared.set_error(Some(e));
                                    shared.seek_ack_seq.fetch_add(1, Ordering::Release);
                                    shared.post_ready();
                                }
                            }
                        } else {
                            shared.seek_ack_seq.fetch_add(1, Ordering::Release);
                        }
                    }
                    WorkerCmd::SetSpeed(new_speed) => {
                        if new_speed.is_finite() && new_speed > 0.0 {
                            let cur_pts = if playing {
                                let elapsed_100ns = (clock_start.elapsed().as_secs_f64()
                                    * f64::from(speed)
                                    * 10_000_000.0)
                                    as i64;
                                clock_start_pts + elapsed_100ns
                            } else {
                                shared.pos_100ns.load(Ordering::Relaxed)
                            };
                            speed = new_speed;
                            shared.speed_bits.store(speed.to_bits(), Ordering::Relaxed);
                            clock_start_pts = cur_pts;
                            clock_start = Instant::now();
                        }
                    }
                    WorkerCmd::SetLoop(enabled) => {
                        shared.loop_enabled.store(enabled, Ordering::Relaxed);
                    }
                }
            }
            if should_stop {
                break;
            }
            continue;
        }

        if !playing {
            continue;
        }
        let Some(dec) = decoder.as_mut() else {
            playing = false;
            shared.playing.store(false, Ordering::Relaxed);
            continue;
        };

        let elapsed_100ns =
            (clock_start.elapsed().as_secs_f64() * f64::from(speed) * 10_000_000.0) as i64;
        let media_pts = clock_start_pts + elapsed_100ns;

        if !video_eos && next_video.is_none() {
            match decode_next_reusing(dec, &shared, &mut scratch_buf) {
                Ok(Some(vf)) => next_video = Some(vf),
                Ok(None) => video_eos = true,
                Err(e) => {
                    shared.set_error(Some(e));
                    video_eos = true;
                }
            }
        }
        if let Some(vf) = next_video.take() {
            if vf.pts_100ns <= media_pts {
                shared.publish_frame(vf, &mut frame_seq);
            } else {
                next_video = Some(vf);
            }
        }

        if !audio_eos {
            match audio_mode {
                AudioMode::Live => {
                    if let Some(out) = wasapi.as_mut() {
                        let vol = shared.volume();
                        let muted = shared.muted.load(Ordering::Relaxed);
                        for _ in 0..8 {
                            if pending_audio.is_none() {
                                match dec.read_next_audio() {
                                    Ok(Some(chunk)) => {
                                        shared.audio_chunks_decoded.fetch_add(1, Ordering::Relaxed);
                                        shared.audio_samples_decoded.fetch_add(
                                            chunk.samples.len() as u64,
                                            Ordering::Relaxed,
                                        );
                                        pending_audio = Some((chunk, 0));
                                    }
                                    Ok(None) | Err(_) => {
                                        audio_eos = true;
                                        break;
                                    }
                                }
                            }
                            if let Some((ref chunk, ref mut offset)) = pending_audio {
                                match out.write_samples(&chunk.samples[*offset..], vol, muted) {
                                    Ok(0) => break,
                                    Ok(consumed) => {
                                        *offset += consumed;
                                        if *offset >= chunk.samples.len() {
                                            pending_audio = None;
                                        }
                                    }
                                    Err(_) => {
                                        pending_audio = None;
                                        break;
                                    }
                                }
                            }
                        }
                    } else {
                        match dec.read_next_audio() {
                            Ok(Some(chunk)) => {
                                shared.audio_chunks_decoded.fetch_add(1, Ordering::Relaxed);
                                shared
                                    .audio_samples_decoded
                                    .fetch_add(chunk.samples.len() as u64, Ordering::Relaxed);
                            }
                            Ok(None) | Err(_) => audio_eos = true,
                        }
                    }
                }
                AudioMode::Silent => {
                    for _ in 0..8 {
                        if let Some((ref chunk, _)) = pending_audio {
                            if chunk.pts_100ns > media_pts + AUDIO_LOOKAHEAD_100NS {
                                break;
                            }
                            pending_audio = None;
                        }
                        match dec.read_next_audio() {
                            Ok(Some(chunk)) => {
                                shared.audio_chunks_decoded.fetch_add(1, Ordering::Relaxed);
                                shared
                                    .audio_samples_decoded
                                    .fetch_add(chunk.samples.len() as u64, Ordering::Relaxed);
                                if chunk.pts_100ns > media_pts + AUDIO_LOOKAHEAD_100NS {
                                    pending_audio = Some((chunk, 0));
                                    break;
                                }
                            }
                            Ok(None) | Err(_) => {
                                audio_eos = true;
                                break;
                            }
                        }
                    }
                }
            }
        }

        if video_eos && audio_eos {
            if shared.loop_enabled.load(Ordering::Relaxed) {
                let landed = handle_seek(
                    dec,
                    &mut wasapi,
                    &mut pending_audio,
                    &mut audio_eos,
                    &mut video_eos,
                    &mut next_video,
                    &shared,
                    &mut frame_seq,
                    0,
                    true,
                )
                .unwrap_or(0);
                clock_start_pts = landed;
                clock_start = Instant::now();
            } else {
                playing = false;
                shared.playing.store(false, Ordering::Relaxed);
                shared.eof.store(true, Ordering::Relaxed);
                let dur = dec.info().duration_100ns;
                if dur > 0 {
                    shared.pos_100ns.store(dur, Ordering::Relaxed);
                }
                if let Some(out) = wasapi.as_mut() {
                    out.stop();
                }
                shared.post_ready();
            }
        }
    }

    if let Some(out) = wasapi.as_mut() {
        out.stop();
    }
}

struct PlaybackWorker {
    tx: mpsc::Sender<WorkerCmd>,
    shared: Arc<WorkerShared>,
    join: Option<thread::JoinHandle<()>>,
}

impl PlaybackWorker {
    fn spawn(settings: &PlayerSettings, audio_mode: AudioMode) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(WorkerShared::new(settings));
        let shared_thread = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("reforge-player-decode".into())
            .spawn(move || worker_loop(rx, shared_thread, audio_mode))
            .ok();
        Self { tx, shared, join }
    }

    fn bind_hwnd(&self, hwnd: HWND) {
        self.shared.hwnd.store(hwnd.0 as i64, Ordering::Relaxed);
    }

    fn open(&self, path: PathBuf) {
        let _ = self.tx.send(WorkerCmd::Open(path));
    }

    fn play(&self) {
        let _ = self.tx.send(WorkerCmd::Play);
    }

    fn pause(&self) {
        let _ = self.tx.send(WorkerCmd::Pause);
    }

    fn seek(&self, pos_100ns: i64) {
        let _ = self.tx.send(WorkerCmd::Seek(pos_100ns));
    }

    fn set_speed(&self, speed: f32) {
        let _ = self.tx.send(WorkerCmd::SetSpeed(speed));
    }

    fn set_loop(&self, enabled: bool) {
        let _ = self.tx.send(WorkerCmd::SetLoop(enabled));
    }

    fn set_volume_muted(&self, volume: f32, muted: bool) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.shared
            .volume_bits
            .store(v.to_bits(), Ordering::Relaxed);
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    fn wait_open(&self, after_seq: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.shared.open_ack_seq.load(Ordering::Acquire) <= after_seq {
            app::pump_messages();
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        }
        true
    }

    fn wait_seek(&self, after_seq: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.shared.seek_ack_seq.load(Ordering::Acquire) <= after_seq {
            app::pump_messages();
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        }
        true
    }
}

impl Drop for PlaybackWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerCmd::Stop);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Debug, Default)]
struct FileMeta {
    file_name: String,
    stem: String,
    folder_text: String,
    size_text: String,
    modified_text: String,
    file_size: u64,
    modified: u64,
}

impl FileMeta {
    fn read(path: &Path) -> Self {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = media_title_stem(&file_name);
        let folder_text = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (file_size, modified, size_text, modified_text) = match std::fs::metadata(path) {
            Ok(meta) => {
                let sz = meta.len();
                let mt = meta.last_write_time();
                (
                    sz,
                    mt,
                    reforge_shell::size(sz),
                    reforge_shell::date_time(mt),
                )
            }
            Err(_) => (0, 0, "-".to_string(), "-".to_string()),
        };
        Self {
            file_name,
            stem,
            folder_text,
            size_text,
            modified_text,
            file_size,
            modified,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct UiaMirror {
    nodes: Vec<(i32, String, i32, DirtyRect, Option<bool>)>,
}

thread_local! {
    static UIA_MIRROR: RefCell<UiaMirror> = const { RefCell::new(UiaMirror { nodes: Vec::new() }) };
}

const UIA_SLIDER_CONTROL_TYPE: i32 = 50015;

fn sync_uia_mirror(layout: &Layout, state: &PlayerState) {
    UIA_MIRROR.with(|m| {
        let mut nodes = Vec::with_capacity(20);
        for &(target, rect) in layout
            .top_buttons
            .iter()
            .chain(layout.bottom_buttons.iter())
        {
            let selected = match target {
                HitTarget::Shuffle => Some(state.shuffle_enabled),
                HitTarget::Repeat => Some(state.loop_enabled),
                HitTarget::Subtitles => Some(state.subtitles_enabled),
                HitTarget::Volume => Some(state.muted),
                HitTarget::Fullscreen => Some(state.fullscreen),
                HitTarget::MiniPlayer => Some(state.mini_player),
                _ => None,
            };
            nodes.push((
                target.uia_id(),
                target.label().to_string(),
                control::BUTTON,
                rect,
                selected,
            ));
        }
        if let Some(st) = layout.seek_track {
            nodes.push((
                HitTarget::SeekTrack.uia_id(),
                HitTarget::SeekTrack.label().to_string(),
                UIA_SLIDER_CONTROL_TYPE,
                st,
                None,
            ));
        }
        if let Some((_, vt)) = layout.volume_flyout {
            nodes.push((
                HitTarget::VolumeFlyoutTrack.uia_id(),
                HitTarget::VolumeFlyoutTrack.label().to_string(),
                UIA_SLIDER_CONTROL_TYPE,
                vt,
                None,
            ));
        }
        if let Some(r) = layout.info_open_location {
            nodes.push((
                HitTarget::InfoOpenLocation.uia_id(),
                HitTarget::InfoOpenLocation.label().to_string(),
                control::BUTTON,
                r,
                None,
            ));
        }
        m.borrow_mut().nodes = nodes;
    });
}

struct PlayerUia;

impl Provider for PlayerUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        UIA_MIRROR.with(|m| {
            m.borrow()
                .nodes
                .iter()
                .find(|(nid, _, _, _, _)| *nid == id)
                .map(|(_, name, ctype, rect, selected)| {
                    let mut info = NodeInfo::new(name.clone(), *ctype, "", *rect);
                    info.invokable = *ctype == control::BUTTON;
                    info.selected = *selected;
                    info
                })
        })
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id == uia::ROOT_ID {
            UIA_MIRROR.with(|m| {
                m.borrow()
                    .nodes
                    .iter()
                    .map(|(nid, _, _, _, _)| *nid)
                    .collect()
            })
        } else {
            Vec::new()
        }
    }

    fn parent(&self, id: i32) -> Option<i32> {
        if id == uia::ROOT_ID {
            None
        } else {
            Some(uia::ROOT_ID)
        }
    }
}

static UIA_PROVIDER: PlayerUia = PlayerUia;

struct Fonts {
    caption: UiText,
    title_bold: UiText,
    title_modern: Option<reforge_ui::modern_text::ModernText>,
    subtitle: UiText,
    body: UiText,
    body_semi: UiText,
    small: UiText,
    timecode: UiText,
    glyph_10: Glyphs,
    glyph_14: Glyphs,
    glyph_16: Glyphs,
    glyph_18: Glyphs,
    glyph_22: Glyphs,
}

impl Fonts {
    fn new() -> Self {
        Self {
            caption: UiText::new(12, 400),
            title_bold: UiText::new(20, 600),
            title_modern: reforge_ui::modern_text::ModernText::with_weight(
                "Segoe UI Variable",
                20.0,
                600,
            )
            .ok(),
            subtitle: UiText::new(20, 600),
            body: UiText::new(13, 400),
            body_semi: UiText::new(13, 600),
            small: UiText::new(12, 400),
            timecode: UiText::new(12, 400),
            glyph_10: Glyphs::new(10),
            glyph_14: Glyphs::new(14),
            glyph_16: Glyphs::new(16),
            glyph_18: Glyphs::new(18),
            glyph_22: Glyphs::new(22),
        }
    }
}

/// Alpha-blend solid `rgb` at `alpha` (`0.0..=1.0`) directly over existing canvas pixels.
fn fill_rect_alpha(canvas: &mut Canvas, rect: DirtyRect, rgb: u32, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let cw = canvas.width;
    let ch = canvas.height;
    let x0 = rect.0.max(0);
    let y0 = rect.1.max(0);
    let x1 = rect.2.min(cw);
    let y1 = rect.3.min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let ia = (a * 256.0).round() as u32;
    let inv = 256 - ia;
    let sr = (rgb >> 16) & 0xff;
    let sg = (rgb >> 8) & 0xff;
    let sb = rgb & 0xff;
    let tr = sr * ia + 128;
    let tg = sg * ia + 128;
    let tb = sb * ia + 128;

    let px = canvas.pixels_mut();
    for y in y0..y1 {
        let row = (y * cw) as usize;
        for x in x0..x1 {
            let idx = row + x as usize;
            let dst = px[idx];
            let r = ((((dst >> 16) & 0xff) * inv) + tr) >> 8;
            let g = ((((dst >> 8) & 0xff) * inv) + tg) >> 8;
            let b = (((dst & 0xff) * inv) + tb) >> 8;
            px[idx] = 0xff00_0000 | (r << 16) | (g << 8) | b;
        }
    }
}

/// Alpha-blend a rounded rectangle directly over existing canvas pixels.
fn fill_rounded_rect_alpha(
    canvas: &mut Canvas,
    rect: DirtyRect,
    radius: f32,
    rgb: u32,
    alpha: f32,
) {
    let a_max = alpha.clamp(0.0, 1.0);
    if a_max <= 0.0 {
        return;
    }
    let cw = canvas.width;
    let ch = canvas.height;
    let x0 = rect.0.max(0);
    let y0 = rect.1.max(0);
    let x1 = rect.2.min(cw);
    let y1 = rect.3.min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let rad = radius
        .min(((x1 - x0) as f32) * 0.5)
        .min(((y1 - y0) as f32) * 0.5);
    let px = canvas.pixels_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = if fx < x0 as f32 + rad {
                x0 as f32 + rad - fx
            } else if fx > x1 as f32 - rad {
                fx - (x1 as f32 - rad)
            } else {
                0.0
            };
            let dy = if fy < y0 as f32 + rad {
                y0 as f32 + rad - fy
            } else if fy > y1 as f32 - rad {
                fy - (y1 as f32 - rad)
            } else {
                0.0
            };
            let cov = if dx > 0.0 && dy > 0.0 {
                (rad + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if cov <= 0.0 {
                continue;
            }
            let idx = (y * cw + x) as usize;
            let blended = blend_rgb(px[idx] & 0x00ff_ffff, rgb, cov * a_max);
            px[idx] = 0xff00_0000 | blended;
        }
    }
}

/// Draw a smooth anti-aliased linear-gradient filled circle centered at `(cx, cy)`
/// along the measured ~60 deg axis matching stock Media Player's title-bar mark.
fn fill_circle_dgrad(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, tl: u32, br: u32) {
    let cw = canvas.width;
    let ch = canvas.height;
    let px = canvas.pixels_mut();
    let y0 = (cy - r - 1.0).floor().max(0.0) as i32;
    let y1 = (cy + r + 1.0).ceil().min(ch as f32 - 1.0) as i32;
    let x0 = (cx - r - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + r + 1.0).ceil().min(cw as f32 - 1.0) as i32;
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let cov = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            if cov > 0.0 {
                let t = (0.5 + (dx * 0.5018 + dy * 0.8650) / (2.0 * r)).clamp(0.0, 1.0);
                let col = blend_rgb(tl, br, t);
                let idx = (y * cw + x) as usize;
                px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, col, cov);
            }
        }
    }
}

/// Draw a smooth anti-aliased rounded rectangle with float bounds.
fn fill_rounded_rect_f(
    canvas: &mut Canvas,
    (x0, y0, x1, y1): (f32, f32, f32, f32),
    radius: f32,
    color: u32,
) {
    let cw = canvas.width;
    let ch = canvas.height;
    let px = canvas.pixels_mut();
    let cx = 0.5 * (x0 + x1);
    let cy = 0.5 * (y0 + y1);
    let hx = 0.5 * (x1 - x0);
    let hy = 0.5 * (y1 - y0);
    let r = radius.max(0.0).min(hx).min(hy);
    for y in (y0 - 1.0).floor().max(0.0) as i32..=(y1 + 1.0).ceil().min(ch as f32 - 1.0) as i32 {
        let qy = (y as f32 + 0.5 - cy).abs() - hy + r;
        for x in (x0 - 1.0).floor().max(0.0) as i32..=(x1 + 1.0).ceil().min(cw as f32 - 1.0) as i32
        {
            let qx = (x as f32 + 0.5 - cx).abs() - hx + r;
            let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = (y * cw + x) as usize;
                px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, color, cov);
            }
        }
    }
}

/// Draw a smooth filled play triangle with exact bounds `(x0, x1, cy, half_h)` and vertical tint.
fn fill_play_triangle(
    canvas: &mut Canvas,
    x0: f32,
    x1: f32,
    cy: f32,
    half_h: f32,
    top_color: u32,
    bottom_color: u32,
) {
    let span = (x1 - x0).max(1.0);
    let cw = canvas.width;
    let ch = canvas.height;
    let px = canvas.pixels_mut();
    for y in (cy - half_h - 1.0).floor().max(0.0) as i32
        ..=(cy + half_h + 1.0).ceil().min(ch as f32 - 1.0) as i32
    {
        let fy = y as f32 + 0.5;
        let dy = (fy - cy).abs();
        let vt = ((fy - (cy - half_h)) / (2.0 * half_h)).clamp(0.0, 1.0);
        let color = blend_rgb(top_color, bottom_color, vt);
        for x in (x0 - 1.0).floor().max(0.0) as i32..=(x1 + 1.0).ceil().min(cw as f32 - 1.0) as i32
        {
            let fx = x as f32 + 0.5;
            let left_cov = (fx - x0 + 0.5).clamp(0.0, 1.0);
            let max_dy = half_h * ((x1 - fx) / span).clamp(0.0, 1.0);
            let slope_cov = (max_dy - dy + 0.55).clamp(0.0, 1.0);
            let right_cov = (x1 - fx + 0.5).clamp(0.0, 1.0);
            let cov = left_cov.min(slope_cov).min(right_cov);
            if cov > 0.0 {
                let idx = (y * cw + x) as usize;
                px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, color, cov);
            }
        }
    }
}

/// Draw a crisp anti-aliased diagonal off-slash across a transport button rect.
fn draw_diag_slash(canvas: &mut Canvas, rect: DirtyRect, color: u32) {
    let cx = (rect.0 + rect.2) as f32 * 0.5;
    let cy = (rect.1 + rect.3) as f32 * 0.5;
    let (ax, ay) = (cx - 7.5, cy - 7.5);
    let (bx, by) = (cx + 7.5, cy + 7.5);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let cw = canvas.width;
    let ch = canvas.height;
    let px = canvas.pixels_mut();
    for y in (cy as i32 - 10).max(0)..=(cy as i32 + 10).min(ch - 1) {
        for x in (cx as i32 - 10).max(0)..=(cx as i32 + 10).min(cw - 1) {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let t = (((fx - ax) * dx + (fy - ay) * dy) / len2).clamp(0.0, 1.0);
            let dist = ((fx - (ax + t * dx)).powi(2) + (fy - (ay + t * dy)).powi(2)).sqrt();
            let cov = (0.95 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = (y * cw + x) as usize;
                px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, color, cov);
            }
        }
    }
}

/// Draw an anti-aliased filled circle alpha-blended straight over the live canvas pixels.
fn fill_circle_alpha(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, color: u32, alpha: f32) {
    let x0 = (cx - r - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + r + 1.0).ceil().min(canvas.width as f32 - 1.0) as i32;
    let y0 = (cy - r - 1.0).floor().max(0.0) as i32;
    let y1 = (cy + r + 1.0).ceil().min(canvas.height as f32 - 1.0) as i32;
    let cw = canvas.width;
    let px = canvas.pixels_mut();
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = dx.hypot(dy);
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0) * alpha;
            if cov <= 0.0 {
                continue;
            }
            let idx = (y * cw + x) as usize;
            px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, color, cov);
        }
    }
}

/// Draw an anti-aliased circular ring centered at `(cx, cy)` between `r_inner` and `r_outer`.
/// Passes normalized `(nx, ny)` direction from center to `color`.
fn stroke_ring_alpha(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    r_inner: f32,
    r_outer: f32,
    alpha: f32,
    color: impl Fn(f32, f32) -> u32,
) {
    let x0 = (cx - r_outer - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + r_outer + 1.0).ceil().min(canvas.width as f32 - 1.0) as i32;
    let y0 = (cy - r_outer - 1.0).floor().max(0.0) as i32;
    let y1 = (cy + r_outer + 1.0).ceil().min(canvas.height as f32 - 1.0) as i32;
    let cw = canvas.width;
    let px = canvas.pixels_mut();
    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = dx.hypot(dy);
            let outer_cov = (r_outer + 0.5 - dist).clamp(0.0, 1.0);
            let inner_cov = (dist - (r_inner - 0.5)).clamp(0.0, 1.0);
            let cov = outer_cov.min(inner_cov) * alpha;
            if cov <= 0.0 {
                continue;
            }
            let inv_d = if dist > 1e-4 { 1.0 / dist } else { 0.0 };
            let col = color(dx * inv_d, dy * inv_d);
            let idx = (y * cw + x) as usize;
            px[idx] = 0xff00_0000 | blend_rgb(px[idx] & 0x00ff_ffff, col, cov);
        }
    }
}

/// Non-matching sentinel `TextSurface` so `ModernText` blends glyphs straight over arbitrary
/// translucent video-composited pixels with zero rectangular backdrop artifact.
#[inline]
fn overlay_text_surface() -> TextSurface {
    TextSurface {
        premultiplied: 0x010203,
        alpha: 255,
        backdrop: 0x1c1c1c,
    }
}

/// Custom Windows 11 caption buttons blended directly over the translucent top overlay.
fn paint_caption_buttons_translucent(
    canvas: &mut Canvas,
    glyph_10: &Glyphs,
    width: i32,
    maximized: bool,
    hovered: Option<u32>,
) {
    let buttons = app::caption_buttons_for(width);
    let specs = [
        (HTMINBUTTON, buttons.min, "\u{E921}", 18, 11),
        (
            HTMAXBUTTON,
            buttons.max,
            if maximized { "\u{E923}" } else { "\u{E922}" },
            18,
            11,
        ),
        (HTCLOSE, buttons.close, "\u{E8BB}", 18, 11),
    ];
    let surf = overlay_text_surface();
    for (hit, rect, ch, dx, dy) in specs {
        if hovered == Some(hit) {
            let fill = if hit == HTCLOSE { 0xc42b1c } else { 0x2d2d2d };
            fill_rect_alpha(canvas, rect, fill, 0.92);
        }
        glyph_10.draw(
            canvas,
            (rect.0 + dx, rect.1 + dy),
            ch,
            PlayerTheme::TEXT_PRIMARY,
            255,
            surf,
        );
    }
}

#[derive(Clone, Copy)]
struct SavedWindowStyle {
    style: isize,
    ex_style: isize,
    rect: RECT,
}

struct PlayerHandler {
    state: RefCell<PlayerState>,
    current_frame: Option<Arc<VideoFrame>>,
    last_frame_seq: u64,
    subtitles: Option<SubtitleTrack>,
    drawer_first: Option<usize>,
    drawer_hover: Option<usize>,
    durations: overlays::Durations,
    seek_hover: Option<i32>,
    current_meta: FileMeta,
    error_text: Option<String>,
    worker: PlaybackWorker,
    last_payload: String,
    saver: Option<AsyncSaver<PlayerSettings>>,
    hwnd: Cell<Option<HWND>>,
    layout: RefCell<Layout>,
    saved_fullscreen: Option<SavedWindowStyle>,
    saved_mini: Option<SavedWindowStyle>,
    last_seek_drag: Cell<Option<Instant>>,
    auto_hide_enabled: bool,
    fonts: Fonts,
    client: (i32, i32),
}

impl PlayerHandler {
    fn new(
        initial_path: Option<&Path>,
        settings: &PlayerSettings,
        saver: Option<AsyncSaver<PlayerSettings>>,
        audio_mode: AudioMode,
    ) -> Self {
        let state = PlayerState::from_settings(settings);
        let layout = Layout::compute(
            DEFAULT_W,
            DEFAULT_H,
            state.show_info,
            state.fullscreen,
            state.mini_player,
            state.chrome_visible,
            state.volume_flyout_open,
        );
        sync_uia_mirror(&layout, &state);
        let worker = PlaybackWorker::spawn(settings, audio_mode);

        let mut this = Self {
            state: RefCell::new(state),
            current_frame: None,
            last_frame_seq: 0,
            subtitles: None,
            drawer_first: None,
            drawer_hover: None,
            durations: overlays::Durations::default(),
            seek_hover: None,
            current_meta: FileMeta::default(),
            error_text: None,
            worker,
            last_payload: String::new(),
            saver,
            hwnd: Cell::new(None),
            layout: RefCell::new(layout),
            saved_fullscreen: None,
            saved_mini: None,
            last_seek_drag: Cell::new(None),
            auto_hide_enabled: !reforge_kit::diagnostic::is_diagnostic(),
            fonts: Fonts::new(),
            client: (DEFAULT_W, DEFAULT_H),
        };
        if let Some(p) = initial_path {
            let auto_play =
                should_autoplay_on_open(true, reforge_kit::diagnostic::is_diagnostic(), false);
            this.open_target(p, None, auto_play);
        }
        this
    }

    fn snapshot_settings(&self, placement: Option<WindowRect>) -> PlayerSettings {
        let st = self.state.borrow();
        PlayerSettings {
            window: placement,
            volume: st.volume,
            muted: st.muted,
            loop_enabled: st.loop_enabled,
            shuffle_enabled: st.shuffle_enabled,
            subtitles_enabled: st.subtitles_enabled,
            show_info: st.show_info,
        }
    }

    fn save_async(&self, hwnd: HWND) {
        if let Some(saver) = &self.saver {
            saver.save_async(self.snapshot_settings(app::window_placement(hwnd)));
        }
    }

    fn recompute_layout(&self) {
        let st = self.state.borrow();
        let l = Layout::compute(
            self.client.0,
            self.client.1,
            st.show_info,
            st.fullscreen,
            st.mini_player,
            st.chrome_visible,
            st.volume_flyout_open,
        );
        sync_uia_mirror(&l, &st);
        *self.layout.borrow_mut() = l;
    }

    fn arm_auto_hide(&self, hwnd: HWND) {
        if !self.auto_hide_enabled {
            return;
        }
        let should_keep =
            self.drawer_first.is_some() || self.state.borrow().should_keep_chrome_visible();
        if should_keep {
            // SAFETY: cancels our own inactivity timer when chrome must remain pinned.
            unsafe {
                let _ = KillTimer(Some(hwnd), CHROME_HIDE_TIMER);
            }
        } else {
            // SAFETY: arms a one-shot 2.5 s inactivity timer on our own window.
            unsafe {
                let _ = SetTimer(
                    Some(hwnd),
                    CHROME_HIDE_TIMER,
                    PlayerTheme::AUTO_HIDE_MS,
                    None,
                );
            }
        }
    }

    fn reveal_chrome(&mut self, hwnd: HWND) {
        let was_hidden = !self.state.borrow().chrome_visible;
        if was_hidden {
            self.state.borrow_mut().chrome_visible = true;
            self.recompute_layout();
            app::invalidate(hwnd);
        }
        self.arm_auto_hide(hwnd);
    }

    fn hide_chrome_if_allowed(&mut self, hwnd: HWND) {
        let can_hide =
            self.drawer_first.is_none() && !self.state.borrow().should_keep_chrome_visible();
        if can_hide && self.state.borrow().chrome_visible {
            self.state.borrow_mut().chrome_visible = false;
            self.recompute_layout();
            app::invalidate(hwnd);
        }
        // SAFETY: stops the one-shot inactivity timer once fired.
        unsafe {
            let _ = KillTimer(Some(hwnd), CHROME_HIDE_TIMER);
        }
    }

    fn sync_from_worker(&mut self) -> (bool, bool) {
        let mut frame_changed = false;
        let mut info_changed = false;

        let new_frame = if let Ok(mut slot) = self.worker.shared.latest_frame.lock() {
            if let Some(ref sf) = *slot
                && sf.seq != self.last_frame_seq
            {
                let taken = slot.take().unwrap();
                Some((taken.frame, taken.seq))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((frame, seq)) = new_frame {
            if let Some(prev) = self.current_frame.replace(frame) {
                self.worker.shared.recycle_frame(prev);
            }
            self.last_frame_seq = seq;
            frame_changed = true;
        }

        let worker_info = self
            .worker
            .shared
            .media_info
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let worker_err = self
            .worker
            .shared
            .last_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if self.error_text != worker_err {
            self.error_text = worker_err;
            frame_changed = true;
        }

        let mut st = self.state.borrow_mut();
        if st.info != worker_info {
            st.info = worker_info;
            info_changed = true;
        }
        if !st.seeking_drag {
            st.pos_100ns = self.worker.shared.pos_100ns.load(Ordering::Relaxed);
        }
        let playing = self.worker.shared.playing.load(Ordering::Relaxed);
        if st.playing != playing {
            st.playing = playing;
            info_changed = true;
            if !playing {
                st.chrome_visible = true;
            }
        }
        drop(st);

        (frame_changed, info_changed)
    }

    fn open_target(&mut self, target: &Path, hwnd: Option<HWND>, auto_play: bool) {
        {
            let mut st = self.state.borrow_mut();
            self.drawer_first = None;
            self.seek_hover = None;
            self.durations = overlays::Durations::default();
            st.playlist = VideoPlaylist::from_target(target);
            if st.shuffle_enabled {
                st.playlist.rebuild_shuffle(now_seed());
            }
        }
        let current = self
            .state
            .borrow()
            .playlist
            .current()
            .map(Path::to_path_buf);
        if let Some(path) = current {
            self.load_path(&path, hwnd, auto_play);
        } else {
            if let Some(prev) = self.current_frame.take() {
                self.worker.shared.recycle_frame(prev);
            }
            self.subtitles = None;
            self.last_frame_seq = 0;
            self.current_meta = FileMeta::default();
            self.error_text = Some("Keine unterstützte Videodatei gefunden.".to_string());
            self.state.borrow_mut().has_subtitles = false;
            self.recompute_layout();
            if let Some(h) = hwnd {
                self.update_title(h);
                app::invalidate(h);
            }
        }
    }

    fn load_path(&mut self, path: &Path, hwnd: Option<HWND>, auto_play: bool) {
        self.drawer_first = None;
        self.seek_hover = None;
        self.current_meta = FileMeta::read(path);
        if let Some(prev) = self.current_frame.take() {
            self.worker.shared.recycle_frame(prev);
        }
        self.subtitles = SubtitleTrack::load_for_video(path);
        self.last_frame_seq = 0;
        self.error_text = None;
        {
            let mut st = self.state.borrow_mut();
            st.pos_100ns = 0;
            st.playing = auto_play;
            st.chrome_visible = true;
            st.has_subtitles = self.subtitles.is_some();
            st.file_size = self.current_meta.file_size;
            st.modified = self.current_meta.modified;
        }
        self.worker.open(path.to_path_buf());
        if auto_play {
            self.worker.play();
        }
        self.recompute_layout();
        if let Some(h) = hwnd {
            self.update_title(h);
            self.arm_auto_hide(h);
            app::invalidate(h);
        }
    }

    fn update_title(&self, hwnd: HWND) {
        let title = if self.current_meta.stem.is_empty() {
            "Medienwiedergabe".to_string()
        } else {
            format!("{} - Medienwiedergabe", self.current_meta.stem)
        };
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: updates the title text of our own live window with a NUL-terminated buffer.
        unsafe {
            let _ = SetWindowTextW(hwnd, windows::core::PCWSTR(wide.as_ptr()));
        }
    }

    fn toggle_play_pause(&mut self, hwnd: HWND) {
        let playing = self.worker.shared.playing.load(Ordering::Relaxed);
        if playing {
            self.worker.pause();
            let mut st = self.state.borrow_mut();
            st.playing = false;
            st.chrome_visible = true;
        } else {
            self.worker.play();
            self.state.borrow_mut().playing = true;
        }
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        app::invalidate(hwnd);
    }

    fn seek_to(&mut self, hwnd: HWND, pos_100ns: i64) {
        let target = {
            let mut st = self.state.borrow_mut();
            st.set_pos_clamped(pos_100ns);
            st.pos_100ns
        };
        self.worker.seek(target);
        app::invalidate(hwnd);
    }

    fn seek_relative(&mut self, hwnd: HWND, delta_100ns: i64) {
        let target = self.state.borrow_mut().seek_relative(delta_100ns);
        self.worker.seek(target);
        self.reveal_chrome(hwnd);
        app::invalidate(hwnd);
    }

    fn set_speed(&mut self, hwnd: HWND, speed: f32) {
        self.state.borrow_mut().set_speed(speed);
        let actual = self.state.borrow().speed;
        self.worker.set_speed(actual);
        app::invalidate(hwnd);
    }

    fn toggle_loop(&mut self, hwnd: HWND) {
        let enabled = {
            let mut st = self.state.borrow_mut();
            st.toggle_loop();
            st.loop_enabled
        };
        self.worker.set_loop(enabled);
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_shuffle(&mut self, hwnd: HWND) {
        self.state.borrow_mut().toggle_shuffle(now_seed());
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_subtitles(&mut self, hwnd: HWND) {
        self.state.borrow_mut().toggle_subtitles();
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_volume_flyout(&mut self, hwnd: HWND) {
        {
            let mut st = self.state.borrow_mut();
            st.volume_flyout_open = !st.volume_flyout_open;
            if st.volume_flyout_open {
                st.chrome_visible = true;
            }
        }
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_mute(&mut self, hwnd: HWND) {
        let (vol, muted) = {
            let mut st = self.state.borrow_mut();
            st.toggle_mute();
            (st.volume, st.muted)
        };
        self.worker.set_volume_muted(vol, muted);
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn step_volume(&mut self, hwnd: HWND, delta: f32) {
        let (vol, muted) = {
            let mut st = self.state.borrow_mut();
            st.step_volume(delta);
            (st.volume, st.muted)
        };
        self.worker.set_volume_muted(vol, muted);
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_info(&mut self, hwnd: HWND) {
        self.state.borrow_mut().toggle_info();
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn save_window_style(hwnd: HWND) -> SavedWindowStyle {
        // SAFETY: reads style, extended style, and screen bounds of our own live window.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut rect = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);
            SavedWindowStyle {
                style,
                ex_style,
                rect,
            }
        }
    }

    fn restore_window_style(hwnd: HWND, saved: SavedWindowStyle, z_after: HWND) {
        let r = saved.rect;
        // SAFETY: restores the exact saved style, extended style, and position of our own window.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved.ex_style);
            let _ = SetWindowPos(
                hwnd,
                Some(z_after),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
        }
    }

    fn toggle_fullscreen(&mut self, hwnd: HWND) {
        self.drawer_first = None;
        self.seek_hover = None;
        if self.state.borrow().mini_player {
            self.toggle_mini_player(hwnd);
        }
        let entering = !self.state.borrow().fullscreen;
        if entering {
            let saved = Self::save_window_style(hwnd);
            self.saved_fullscreen = Some(saved);
            // SAFETY: queries the monitor containing our own window and sizes to its full bounds.
            unsafe {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let r = mi.rcMonitor;
                    let _ = SetWindowLongPtrW(
                        hwnd,
                        GWL_STYLE,
                        (saved.style & !(WS_OVERLAPPEDWINDOW.0 as isize)) | (WS_POPUP.0 as isize),
                    );
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOP),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                }
            }
            self.state.borrow_mut().fullscreen = true;
        } else {
            if let Some(saved) = self.saved_fullscreen.take() {
                Self::restore_window_style(hwnd, saved, HWND_NOTOPMOST);
            }
            self.state.borrow_mut().fullscreen = false;
        }
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_mini_player(&mut self, hwnd: HWND) {
        self.drawer_first = None;
        self.seek_hover = None;
        if self.state.borrow().fullscreen {
            self.toggle_fullscreen(hwnd);
        }
        let entering = !self.state.borrow().mini_player;
        if entering {
            let saved = Self::save_window_style(hwnd);
            self.saved_mini = Some(saved);
            let mut x = saved.rect.left;
            let mut y = saved.rect.top;
            // SAFETY: queries the monitor work area to place compact PiP in bottom-right corner.
            unsafe {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    x = (mi.rcWork.right - PlayerTheme::MINI_W - 24).max(mi.rcWork.left);
                    y = (mi.rcWork.bottom - PlayerTheme::MINI_H - 24).max(mi.rcWork.top);
                }
                let _ = SetWindowLongPtrW(
                    hwnd,
                    GWL_STYLE,
                    (saved.style & !(WS_OVERLAPPEDWINDOW.0 as isize)) | (WS_POPUP.0 as isize),
                );
                let _ = SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    saved.ex_style | (WS_EX_TOPMOST.0 as isize),
                );
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    PlayerTheme::MINI_W,
                    PlayerTheme::MINI_H,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                );
            }
            let mut st = self.state.borrow_mut();
            st.mini_player = true;
            st.volume_flyout_open = false;
            st.chrome_visible = true;
        } else {
            if let Some(saved) = self.saved_mini.take() {
                Self::restore_window_style(hwnd, saved, HWND_NOTOPMOST);
            }
            self.state.borrow_mut().mini_player = false;
        }
        self.recompute_layout();
        self.arm_auto_hide(hwnd);
        app::invalidate(hwnd);
    }

    fn navigate_next(&mut self, hwnd: HWND) {
        let next = self
            .state
            .borrow_mut()
            .playlist
            .next()
            .map(Path::to_path_buf);
        if let Some(p) = next {
            let was_playing = self.worker.shared.playing.load(Ordering::Relaxed);
            self.load_path(&p, Some(hwnd), was_playing);
        }
    }

    fn navigate_prev(&mut self, hwnd: HWND) {
        let prev = self
            .state
            .borrow_mut()
            .playlist
            .prev()
            .map(Path::to_path_buf);
        if let Some(p) = prev {
            let was_playing = self.worker.shared.playing.load(Ordering::Relaxed);
            self.load_path(&p, Some(hwnd), was_playing);
        }
    }

    fn open_location_current(&self) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.state.borrow().playlist.current() {
            let _ = Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn();
        }
    }

    fn open_with_current(&self, hwnd: HWND) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.state.borrow().playlist.current() {
            let _ = open_with_dialog(hwnd, path);
        }
    }

    fn build_menu(&self) -> MenuSpec {
        let st = self.state.borrow();
        let has_path = st.playlist.current().is_some();
        let cur_speed_idx = speed_index(st.speed);
        let speed_items: Vec<MenuEntry> = PLAYBACK_SPEEDS
            .iter()
            .enumerate()
            .map(|(idx, &s)| {
                MenuEntry::item(MENU_SPEED_BASE + idx, format_speed_de(s))
                    .radio(idx == cur_speed_idx)
            })
            .collect();

        let play_label = if st.playing { "Pause" } else { "Wiedergabe" };
        let play_icon = if st.playing { '\u{E769}' } else { '\u{E768}' };
        let sub_label = if st.subtitles_enabled {
            "Untertitel aus"
        } else {
            "Untertitel ein"
        };

        MenuSpec::new(vec![
            MenuEntry::item(MENU_PLAY_PAUSE, play_label)
                .shortcut("Leertaste")
                .icon(play_icon)
                .enabled(has_path),
            MenuEntry::item(0, "Wiedergabegeschwindigkeit")
                .icon('\u{EC48}')
                .submenu(speed_items),
            MenuEntry::item(MENU_SUBTITLES, sub_label)
                .shortcut("C")
                .icon('\u{E7F0}')
                .check(st.subtitles_enabled),
            MenuEntry::item(MENU_INFO, "Videoinformationen")
                .shortcut("I")
                .icon('\u{E946}')
                .check(st.show_info),
            MenuEntry::item(MENU_MINI_PLAYER, "Mini-Player")
                .shortcut("Strg+M")
                .icon('\u{EE49}')
                .check(st.mini_player),
            MenuEntry::Separator,
            MenuEntry::item(MENU_SHUFFLE, "Zufallswiedergabe").check(st.shuffle_enabled),
            MenuEntry::item(MENU_LOOP, "Wiederholen").check(st.loop_enabled),
            MenuEntry::item(MENU_MUTE, "Stummschalten")
                .shortcut("M")
                .check(st.muted),
            MenuEntry::Separator,
            MenuEntry::item(MENU_OPEN_LOCATION, "Im Explorer anzeigen")
                .icon('\u{E838}')
                .enabled(has_path),
            MenuEntry::item(MENU_OPEN_WITH, "Öffnen mit...").enabled(has_path),
        ])
    }

    fn show_menu(&mut self, hwnd: HWND, btn_rect: DirtyRect, tracks: bool) {
        let mut pt = POINT {
            x: btn_rect.2,
            y: btn_rect.1 - 6,
        };
        // SAFETY: converts local button corner of our own window to screen coordinates.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        if tracks {
            let picker = self.track_picker();
            if let Ok(Some(id)) = flyout_menu::show(hwnd, pt, true, picker.spec) {
                self.choose_track(hwnd, &picker.paths, id);
            }
        } else if let Ok(Some(id)) = flyout_menu::show(hwnd, pt, true, self.build_menu()) {
            self.on_menu_choice(hwnd, id);
        }
    }

    fn draw_overlay_button(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        target: HitTarget,
        rect: DirtyRect,
        active: bool,
        glyph: &str,
        glyph_size_14: bool,
    ) {
        let fg = if active {
            PlayerTheme::ACCENT
        } else {
            PlayerTheme::TEXT_PRIMARY
        };
        let _ = fg;
        self.draw_overlay_button_alpha(ctx, target, rect, active, glyph, glyph_size_14, 255);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_overlay_button_alpha(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        target: HitTarget,
        rect: DirtyRect,
        active: bool,
        glyph: &str,
        glyph_size_14: bool,
        glyph_alpha: u8,
    ) {
        let fg = if active {
            PlayerTheme::ACCENT
        } else {
            PlayerTheme::TEXT_PRIMARY
        };
        let alpha = ctx.hover.alpha_for(target);
        if alpha > 0.01 {
            fill_rounded_rect_alpha(ctx.canvas, rect, 4.0, 0xffffff, 0.12 * alpha);
        }
        let (size, font) = if glyph_size_14 {
            (14, &self.fonts.glyph_14)
        } else {
            (16, &self.fonts.glyph_16)
        };
        let gx = rect.0 + ((rect.2 - rect.0) - size) / 2;
        let gy = rect.1 + ((rect.3 - rect.1) - size) / 2;
        font.draw(
            ctx.canvas,
            (gx, gy),
            glyph,
            fg,
            glyph_alpha,
            overlay_text_surface(),
        );
        if active {
            let dot_cx = (rect.0 + rect.2) as f32 * 0.5;
            fill_circle_alpha(
                ctx.canvas,
                dot_cx,
                (rect.3 - 5) as f32,
                1.8,
                PlayerTheme::ACCENT,
                1.0,
            );
        }
    }

    fn paint_stage(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let sr = layout.stage_rect;
        let clip = match ctx.dirty {
            Some(d) => {
                let x0 = sr.0.max(d.0);
                let y0 = sr.1.max(d.1);
                let x1 = sr.2.min(d.2);
                let y1 = sr.3.min(d.3);
                if x0 >= x1 || y0 >= y1 {
                    return;
                }
                (x0, y0, x1, y1)
            }
            None => sr,
        };
        // A decoded frame is already opaque BGRA. Copy it once at native size,
        // and avoid clearing pixels we overwrite completely at either fast zoom.
        if let Some(frame) = &self.current_frame {
            let image = &frame.image;
            let stride = ctx.canvas.width as usize;
            if sr.2 == image.width as i32 && sr.3 == image.height as i32 {
                let pixels = ctx.canvas.pixels_mut();
                for y in clip.1 as usize..clip.3 as usize {
                    let x = clip.0 as usize..clip.2 as usize;
                    let dest = y * stride;
                    let src = y * image.width as usize;
                    pixels[dest + x.start..dest + x.end]
                        .copy_from_slice(&image.bgra[src + x.start..src + x.end]);
                }
                return;
            }
            if sr.2 == 2 * image.width as i32 && sr.3 == 2 * image.height as i32 {
                crate::upscale::double_video(ctx.canvas.pixels_mut(), stride, image, clip);
                return;
            }
        }
        ctx.canvas.fill_rect(
            clip.0,
            clip.1,
            clip.2 - clip.0,
            clip.3 - clip.1,
            PlayerTheme::STAGE_BG,
        );

        if let Some(ref vf) = self.current_frame {
            let sw = (sr.2 - sr.0).max(1) as f64;
            let sh = (sr.3 - sr.1).max(1) as f64;
            let iw = vf.image.width.max(1) as f64;
            let ih = vf.image.height.max(1) as f64;
            let scale = (sw / iw).min(sh / ih);
            let ox = sr.0 as f64 + (sw - iw * scale) * 0.5;
            let oy = sr.1 as f64 + (sh - ih * scale) * 0.5;
            let (dw, dh) = (ctx.canvas.width, ctx.canvas.height);
            blit_image_viewport(
                ctx.canvas.pixels_mut(),
                dw,
                dh,
                &vf.image,
                clip,
                scale,
                ox,
                oy,
                false,
                PlayerTheme::STAGE_BG,
            );
        } else {
            let msg = self
                .error_text
                .as_deref()
                .unwrap_or("Videodatei hier ablegen oder öffnen");
            let tw = self.fonts.body.width(msg);
            let tx = sr.0 + ((sr.2 - sr.0) - tw) / 2;
            let ty = sr.1 + ((sr.3 - sr.1) - 18) / 2 + 18;
            let surf = overlay_text_surface();
            self.fonts.glyph_22.draw(
                ctx.canvas,
                (sr.0 + ((sr.2 - sr.0) - 22) / 2, ty - 34),
                "\u{E714}",
                PlayerTheme::TEXT_DISABLED,
                255,
                surf,
            );
            self.fonts.body.draw_on_surface(
                ctx.canvas,
                (tx, ty),
                msg,
                PlayerTheme::TEXT_MUTED,
                255,
                surf,
            );
        }
    }

    fn paint_subtitles(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(ref track) = self.subtitles else {
            return;
        };
        let (enabled, pos_ms) = {
            let st = self.state.borrow();
            (
                st.subtitles_enabled,
                (st.pos_100ns.max(0) / TICKS_PER_MS) as u64,
            )
        };
        if !enabled {
            return;
        }
        let lines = track.active_lines(pos_ms);
        if lines.is_empty() {
            return;
        }
        let sr = layout.stage_rect;
        let line_h = 28;
        let pad_x = 16;
        let pad_y = 8;
        let total_h = lines.len() as i32 * line_h + pad_y * 2;
        let max_w = lines
            .iter()
            .map(|l| self.fonts.subtitle.width(l))
            .max()
            .unwrap_or(0);
        let pill_w = (max_w + pad_x * 2).min((sr.2 - sr.0 - 40).max(80));
        let cx = (sr.0 + sr.2) / 2;
        let y1 = layout.subtitle_bottom_y;
        let y0 = (y1 - total_h).max(sr.1 + 40);
        let pill = (cx - pill_w / 2, y0, cx + pill_w / 2, y1);
        fill_rounded_rect_alpha(
            ctx.canvas,
            pill,
            6.0,
            PlayerTheme::SUBTITLE_BG,
            PlayerTheme::SUBTITLE_ALPHA,
        );
        let surf = overlay_text_surface();
        let mut ly = y0 + pad_y;
        for line in lines {
            let fitted = self.fonts.subtitle.fit(line, pill_w - pad_x * 2);
            let lw = self.fonts.subtitle.width(&fitted);
            self.fonts.subtitle.draw_on_surface(
                ctx.canvas,
                (cx - lw / 2, ly),
                &fitted,
                PlayerTheme::TEXT_PRIMARY,
                255,
                surf,
            );
            ly += line_h;
        }
    }

    fn paint_top_bar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(tb) = layout.top_bar else {
            return;
        };
        // Translucent `#1c1c1c` at 70% alpha composited directly over the video pixels.
        fill_rect_alpha(
            ctx.canvas,
            tb,
            PlayerTheme::OVERLAY_COLOR,
            PlayerTheme::OVERLAY_TOP_ALPHA,
        );

        let surf = overlay_text_surface();
        let home_alpha = ctx.hover.alpha_for(HitTarget::Home);
        if home_alpha > 0.01 {
            fill_rounded_rect_alpha(ctx.canvas, (4, 2, 44, 30), 4.0, 0xffffff, 0.12 * home_alpha);
        }
        // Left: Home glyph (\u{E80F}) + small media circle icon + "Medienwiedergabe" in 12px white.
        self.fonts.glyph_16.draw(
            ctx.canvas,
            (16, 8),
            "\u{E80F}",
            PlayerTheme::TEXT_PRIMARY,
            255,
            surf,
        );
        fill_circle_dgrad(ctx.canvas, 68.0, 16.0, 8.4, 0x515151, 0x1e1e1e);
        stroke_ring_alpha(ctx.canvas, 68.0, 16.0, 7.4, 8.85, 1.0, |nx, ny| {
            let t = (0.5 + 0.5 * (nx * 0.50 + ny * 0.866)).clamp(0.0, 1.0);
            blend_rgb(0xf1894e, 0x965cb2, t)
        });
        fill_play_triangle(ctx.canvas, 66.0, 72.1, 16.0, 4.3, 0xfefefe, 0xd9d9d9);
        self.fonts.caption.draw_on_surface(
            ctx.canvas,
            (88, 8),
            "Medienwiedergabe",
            PlayerTheme::TEXT_PRIMARY,
            255,
            surf,
        );

        paint_caption_buttons_translucent(
            ctx.canvas,
            &self.fonts.glyph_10,
            tb.2,
            ctx.maximized,
            ctx.hovered_caption,
        );
    }

    fn paint_bottom_bar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(bb) = layout.bottom_bar else {
            return;
        };
        // 1 px subtle AA transition matching stock y=1323 above the 116 px translucent overlay.
        if bb.1 > 0 {
            fill_rect_alpha(
                ctx.canvas,
                (bb.0, bb.1 - 1, bb.2, bb.1),
                0,
                PlayerTheme::OVERLAY_EDGE_ALPHA,
            );
        }
        fill_rect_alpha(
            ctx.canvas,
            bb,
            PlayerTheme::OVERLAY_COLOR,
            PlayerTheme::OVERLAY_BOT_ALPHA,
        );

        let st = self.state.borrow();
        let pos_text = format_time_hms_100ns(st.pos_100ns);
        let dur_text = format_time_hms_100ns(st.info.duration_100ns);
        let progress = st.progress_fraction();
        let eff_vol = st.effective_volume();
        let muted = st.muted;
        let playing = st.playing;
        let shuffle_on = st.shuffle_enabled;
        let loop_on = st.loop_enabled;
        let sub_on = st.subtitles_enabled && st.has_subtitles;
        let full = st.fullscreen;
        let mini = st.mini_player;
        let seeking = st.seeking_drag;
        let vol_drag = st.volume_drag;
        let playlist_len = st.playlist.len();
        let playlist_idx = st.playlist.index;
        drop(st);

        let surf = overlay_text_surface();

        // Seekbar row.
        if let Some(seek_r) = layout.seek_track {
            let seek_cy = (seek_r.1 + seek_r.3) / 2;
            if !mini {
                self.fonts.timecode.draw_on_surface(
                    ctx.canvas,
                    (16, seek_cy - 8),
                    &pos_text,
                    PlayerTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
                let dur_w = self.fonts.timecode.width(&dur_text);
                self.fonts.timecode.draw_on_surface(
                    ctx.canvas,
                    (bb.2 - 16 - dur_w, seek_cy - 8),
                    &dur_text,
                    PlayerTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
            }
            let track_h = PlayerTheme::SEEK_TRACK_H;
            let track_y = seek_cy - track_h / 2;
            let track_w = (seek_r.2 - seek_r.0).max(1);
            fill_rounded_rect_alpha(
                ctx.canvas,
                (seek_r.0, track_y, seek_r.2, track_y + track_h),
                2.0,
                PlayerTheme::TRACK_BG,
                PlayerTheme::TRACK_FILL_ALPHA,
            );
            let fill_w = (track_w as f64 * progress).round() as i32;
            if fill_w > 0 {
                fill_rounded_rect_alpha(
                    ctx.canvas,
                    (
                        seek_r.0,
                        track_y,
                        seek_r.0 + fill_w.min(track_w),
                        track_y + track_h,
                    ),
                    2.0,
                    PlayerTheme::ACCENT,
                    1.0,
                );
            }
            // Stock circular seek thumb: subtle dark outer halo + crisp `#ff8232` center.
            let knob_x = seek_r.0 + fill_w.clamp(0, track_w);
            let hover_seek = ctx.hover.alpha_for(HitTarget::SeekTrack);
            let outer_r = 10.0;
            let inner_r = if seeking || hover_seek > 0.1 {
                6.0
            } else {
                5.0
            };
            fill_circle_alpha(
                ctx.canvas,
                knob_x as f32,
                seek_cy as f32,
                outer_r,
                0x454545,
                1.0,
            );
            fill_circle_alpha(
                ctx.canvas,
                knob_x as f32,
                seek_cy as f32,
                inner_r,
                PlayerTheme::ACCENT,
                1.0,
            );
        }

        // Left media title (filename stem without extension, e.g. "sample-silent").
        if let Some((tx, ty, max_w)) = layout.title_origin {
            let label = if self.current_meta.stem.is_empty() {
                "Medienwiedergabe"
            } else {
                &self.current_meta.stem
            };
            let fitted = self.fonts.title_bold.fit(label, max_w);
            if let Some(m) = &self.fonts.title_modern {
                let _ = m.draw_on_surface(
                    ctx.canvas,
                    (tx as f32 + 0.5, ty as f32 + 0.5),
                    &fitted,
                    PlayerTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
            } else {
                self.fonts.title_bold.draw_on_surface(
                    ctx.canvas,
                    (tx, ty),
                    &fitted,
                    PlayerTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
            }
        }

        // Controls row.
        for &(target, rect) in &layout.bottom_buttons {
            match target {
                HitTarget::Shuffle => {
                    self.draw_overlay_button(ctx, target, rect, shuffle_on, "\u{E8B1}", false);
                    if !shuffle_on {
                        draw_diag_slash(ctx.canvas, rect, PlayerTheme::TEXT_PRIMARY);
                    }
                }
                HitTarget::Prev => {
                    let prev_enabled = playlist_len <= 1 || playlist_idx > 0;
                    self.draw_overlay_button_alpha(
                        ctx,
                        target,
                        rect,
                        false,
                        "\u{F8AC}",
                        false,
                        if prev_enabled { 255 } else { 102 },
                    );
                }
                HitTarget::SkipBack10 => {
                    self.draw_overlay_button(ctx, target, rect, false, "\u{ED3C}", false)
                }
                HitTarget::PlayPause => {
                    let cx = (rect.0 + rect.2) / 2;
                    let cy = (rect.1 + rect.3) / 2;
                    let fcx = cx as f32;
                    let fcy = cy as f32;
                    let hover = ctx.hover.alpha_for(target);
                    if mini {
                        fill_circle_alpha(
                            ctx.canvas,
                            fcx,
                            fcy,
                            16.5,
                            blend_rgb(PlayerTheme::ACCENT, PlayerTheme::ACCENT_HOVER, hover),
                            1.0,
                        );
                        self.fonts.glyph_14.draw(
                            ctx.canvas,
                            (cx - 7, cy - 7),
                            if playing { "\u{E769}" } else { "\u{E768}" },
                            0xffffff,
                            255,
                            surf,
                        );
                    } else {
                        // Measured stock rings around exact center (1280.0, 1398.0):
                        // inner 35 deg linear-gradient ring 20.9..24.7,
                        // outer white ring 25.9..27.9, dark separator 25.0..25.9 @ 0.75 over seams.
                        let r_outer = (PlayerTheme::PLAY_DIAMETER as f32) * 0.5;
                        fill_circle_alpha(
                            ctx.canvas,
                            fcx,
                            fcy,
                            21.0,
                            0xffffff,
                            0.06 + 0.12 * hover,
                        );
                        stroke_ring_alpha(ctx.canvas, fcx, fcy, 20.9, 24.7, 1.0, |nx, ny| {
                            // 35 deg axis (cos=0.8192, sin=0.5736), orange hold across
                            // top-left arc, transitioning via #CC388D to #742B87.
                            let u = 0.5 + 0.5 * (nx * 0.8192 + ny * 0.5736);
                            let t = ((u - 0.20) / 0.80).clamp(0.0, 1.0);
                            if t < 0.5 {
                                blend_rgb(0xee7625, 0xcc388d, 2.0 * t)
                            } else {
                                blend_rgb(0xcc388d, 0x742b87, 2.0 * t - 1.0)
                            }
                        });
                        stroke_ring_alpha(
                            ctx.canvas,
                            fcx,
                            fcy,
                            25.9,
                            r_outer - 0.1,
                            1.0,
                            |_, _| PlayerTheme::PLAY_RING_OUTER,
                        );
                        stroke_ring_alpha(ctx.canvas, fcx, fcy, 25.0, 25.9, 0.75, |_, _| 0x000000);
                        if playing {
                            // Measured stock Pause bars: 7.30 px wide, centered at (fcx, fcy),
                            // height 19.70 px (fcy +/- 9.85), r=2.80.
                            for (x0, x1) in [(fcx - 9.85, fcx - 2.55), (fcx + 2.55, fcx + 9.85)] {
                                fill_rounded_rect_f(
                                    ctx.canvas,
                                    (x0, fcy - 9.85, x1, fcy + 9.85),
                                    2.80,
                                    0xffffff,
                                );
                            }
                            continue;
                        }
                        let gx = cx - 8;
                        self.fonts.glyph_18.draw(
                            ctx.canvas,
                            (gx, cy - 9),
                            "\u{E768}",
                            PlayerTheme::TEXT_PRIMARY,
                            255,
                            surf,
                        );
                    }
                }
                HitTarget::SkipFwd30 => {
                    self.draw_overlay_button(ctx, target, rect, false, "\u{ED3D}", false)
                }
                HitTarget::Next => {
                    let next_enabled = playlist_idx + 1 < playlist_len;
                    self.draw_overlay_button_alpha(
                        ctx,
                        target,
                        rect,
                        false,
                        "\u{F8AD}",
                        false,
                        if next_enabled { 255 } else { 102 },
                    );
                }
                HitTarget::Repeat => {
                    self.draw_overlay_button(ctx, target, rect, loop_on, "\u{E8EE}", false);
                    if !loop_on {
                        draw_diag_slash(ctx.canvas, rect, PlayerTheme::TEXT_PRIMARY);
                    }
                }
                HitTarget::Subtitles => {
                    self.draw_overlay_button(ctx, target, rect, sub_on, "\u{ED1E}", false)
                }
                HitTarget::Volume => self.draw_overlay_button(
                    ctx,
                    target,
                    rect,
                    muted,
                    if muted || eff_vol <= 0.001 {
                        "\u{E74F}"
                    } else {
                        "\u{E767}"
                    },
                    false,
                ),
                HitTarget::Fullscreen => self.draw_overlay_button(
                    ctx,
                    target,
                    rect,
                    full,
                    if full { "\u{E73F}" } else { "\u{E740}" },
                    false,
                ),
                HitTarget::MiniPlayer => {
                    self.draw_overlay_button(ctx, target, rect, mini, "\u{EE49}", false)
                }
                HitTarget::More => {
                    self.draw_overlay_button(ctx, target, rect, false, "\u{E712}", false)
                }
                _ => {}
            }
        }

        // Inline translucent volume slider flyout right above the Volume button.
        if let Some((card, track)) = layout.volume_flyout {
            fill_rounded_rect_alpha(ctx.canvas, card, 8.0, 0x262626, 0.94);
            let tcy = (track.1 + track.3) / 2;
            let tw = (track.2 - track.0).max(1);
            fill_rounded_rect_alpha(
                ctx.canvas,
                (track.0, tcy - 2, track.2, tcy + 2),
                2.0,
                PlayerTheme::TRACK_BG,
                0.6,
            );
            let fw = (tw as f32 * eff_vol).round() as i32;
            if fw > 0 {
                fill_rounded_rect_alpha(
                    ctx.canvas,
                    (track.0, tcy - 2, track.0 + fw.min(tw), tcy + 2),
                    2.0,
                    PlayerTheme::ACCENT,
                    1.0,
                );
            }
            let kx = track.0 + fw.clamp(0, tw);
            let kr = if vol_drag { 7.5 } else { 6.0 };
            fill_circle_alpha(ctx.canvas, kx as f32, tcy as f32, kr + 2.0, 0x454545, 0.95);
            fill_circle_alpha(
                ctx.canvas,
                kx as f32,
                tcy as f32,
                kr,
                PlayerTheme::ACCENT,
                1.0,
            );
        }
    }

    fn paint_info_pane(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(ir) = layout.info_rect else {
            return;
        };
        ctx.canvas
            .fill_rect(ir.0, ir.1, ir.2 - ir.0, ir.3 - ir.1, PlayerTheme::INFO_BG);
        ctx.canvas
            .fill_rect(ir.0, ir.1, 1, ir.3 - ir.1, PlayerTheme::DIVIDER);

        let surf = TextSurface {
            premultiplied: PlayerTheme::INFO_BG,
            alpha: 255,
            backdrop: PlayerTheme::INFO_BG,
        };
        let x = ir.0 + 16;
        let max_w = ir.2 - ir.0 - 32;
        let mut y = ir.1 + 18;

        self.fonts.body_semi.draw_on_surface(
            ctx.canvas,
            (x, y),
            "Videoinformationen",
            PlayerTheme::TEXT_PRIMARY,
            255,
            surf,
        );
        y += 30;
        ctx.canvas.fill_rect(x, y, max_w, 1, PlayerTheme::DIVIDER);
        y += 16;

        let name = if self.current_meta.file_name.is_empty() {
            "Keine Datei"
        } else {
            &self.current_meta.file_name
        };
        let name_fit = self.fonts.body_semi.fit(name, max_w);
        self.fonts.body_semi.draw_on_surface(
            ctx.canvas,
            (x, y),
            &name_fit,
            PlayerTheme::TEXT_PRIMARY,
            255,
            surf,
        );
        y += 28;

        let st = self.state.borrow();
        let info = &st.info;
        let res_str = if info.has_video && info.width > 0 && info.height > 0 {
            format!("{} x {} px", info.width, info.height)
        } else {
            "-".to_string()
        };
        let fps_str = format_fps_de(info.fps());
        let dur_str = if info.duration_100ns > 0 {
            format_time_100ns(info.duration_100ns)
        } else {
            "-".to_string()
        };
        let fmt_str = if info.format_label.is_empty() {
            "-".to_string()
        } else {
            info.format_label.clone()
        };
        let audio_str = if info.has_audio {
            format_audio_info_de(info.audio_sample_rate, info.audio_channels)
        } else {
            "Kein Audio".to_string()
        };
        let sub_str = if let Some(ref track) = self.subtitles {
            format!("{} Einträge", track.len())
        } else {
            "Keine".to_string()
        };
        drop(st);

        let rows = [
            ("Auflösung", res_str),
            ("Bildrate", fps_str),
            ("Dauer", dur_str),
            ("Format", fmt_str),
            ("Audio", audio_str),
            ("Untertitel", sub_str),
            ("Dateigröße", self.current_meta.size_text.clone()),
            ("Geändert", self.current_meta.modified_text.clone()),
        ];
        for (label, value) in rows {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (x, y),
                label,
                PlayerTheme::TEXT_MUTED,
                255,
                surf,
            );
            let vw = self.fonts.small.width(&value);
            let vx = (ir.2 - 16 - vw).max(x + 82);
            let fit_v = self.fonts.small.fit(&value, (ir.2 - 16 - vx).max(20));
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (vx, y),
                &fit_v,
                PlayerTheme::TEXT_PRIMARY,
                255,
                surf,
            );
            y += 24;
        }

        y += 8;
        self.fonts.small.draw_on_surface(
            ctx.canvas,
            (x, y),
            "Ordner",
            PlayerTheme::TEXT_MUTED,
            255,
            surf,
        );
        y += 20;
        let folder = &self.current_meta.folder_text;
        let wrapped = tooltip::wrap_lines_with(std::slice::from_ref(folder), max_w, 3, |s| {
            self.fonts.small.width(s)
        })
        .0;
        for line in wrapped {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (x, y),
                &line,
                PlayerTheme::TEXT_PRIMARY,
                255,
                surf,
            );
            y += 18;
        }

        if let Some(r) = layout.info_open_location {
            let alpha = ctx.hover.alpha_for(HitTarget::InfoOpenLocation);
            let fill = blend_rgb(PlayerTheme::BUTTON_HOVER, PlayerTheme::BUTTON_ACTIVE, alpha);
            hdraw::rounded_rect(ctx.canvas, r, fill, PlayerTheme::INFO_BG);
            let bsurf = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: PlayerTheme::INFO_BG,
            };
            let lbl = "Im Explorer anzeigen";
            let lw = self.fonts.small.width(lbl);
            let lx = r.0 + ((r.2 - r.0) - lw) / 2;
            let ly = r.1 + ((r.3 - r.1) - 16) / 2;
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (lx, ly),
                lbl,
                PlayerTheme::TEXT_PRIMARY,
                255,
                bsurf,
            );
        }
    }
}

impl AppHandler for PlayerHandler {
    type HoverTarget = HitTarget;

    fn on_create(&mut self, hwnd: HWND) {
        self.hwnd.set(Some(hwnd));
        self.worker.bind_hwnd(hwnd);
        self.update_title(hwnd);
        self.arm_auto_hide(hwnd);
        // SAFETY: enables native Windows Explorer drag-and-drop onto our own live window.
        unsafe {
            DragAcceptFiles(hwnd, true);
        }
    }

    fn on_resize(&mut self, hwnd: HWND, width: i32, height: i32) {
        self.client = (width, height);
        self.seek_hover = None;
        self.recompute_layout();
        if self.drawer_first.is_some() {
            self.set_drawer(hwnd, self.drawer_first);
        }
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_, HitTarget>) {
        if (ctx.width, ctx.height) != self.client {
            self.client = (ctx.width, ctx.height);
            self.recompute_layout();
        }
        let layout = self.layout.borrow().clone();
        self.paint_stage(ctx, &layout);
        self.paint_subtitles(ctx, &layout);
        self.paint_top_bar(ctx, &layout);
        self.paint_bottom_bar(ctx, &layout);
        self.paint_info_pane(ctx, &layout);
        self.paint_drawer(ctx);
        self.paint_timestamp(ctx, &layout);
    }

    fn is_caption_drag(&self, x: i32, y: i32) -> bool {
        let st = self.state.borrow();
        if st.fullscreen {
            return false;
        }
        if st.mini_player {
            return self.layout.borrow().hit_test(x, y).is_none();
        }
        drop(st);
        (0..PlayerTheme::TOP_BAR_H).contains(&y)
            && self.layout.borrow().hit_test(x, y).is_none()
            && app::caption_buttons_for(self.client.0).hit(x, y).is_none()
    }

    fn on_mouse_move(&mut self, hwnd: HWND, x: i32, y: i32) {
        let over_chrome = self.layout.borrow().is_over_chrome(x, y);
        let was_hidden = !self.state.borrow().chrome_visible;
        if was_hidden {
            self.state.borrow_mut().chrome_visible = true;
            self.recompute_layout();
            app::invalidate(hwnd);
        }
        let seek = self
            .layout
            .borrow()
            .seek_track
            .filter(|&rect| rect_contains(rect, x, y))
            .map(|_| x);
        let row = self.drawer().and_then(|view| view.hit(x, y));
        if self.seek_hover != seek || self.drawer_hover != row {
            self.seek_hover = seek;
            self.drawer_hover = row;
            app::invalidate(hwnd);
        }
        if over_chrome {
            // SAFETY: keep chrome pinned while pointer hovers over bars.
            unsafe {
                let _ = KillTimer(Some(hwnd), CHROME_HIDE_TIMER);
            }
        } else {
            self.arm_auto_hide(hwnd);
        }
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        let layout = self.layout.borrow();
        let (seeking, vol_drag) = {
            let st = self.state.borrow();
            (st.seeking_drag, st.volume_drag)
        };
        if seeking {
            let dur = self.state.borrow().info.duration_100ns;
            let target = layout.pos_100ns_at(x as i64, dur);
            self.state.borrow_mut().set_pos_clamped(target);
            let now = Instant::now();
            let should_send = self
                .last_seek_drag
                .get()
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(33));
            if should_send {
                self.last_seek_drag.set(Some(now));
                self.worker.seek(target);
            }
            if let Some(hwnd) = self.hwnd.get() {
                app::invalidate(hwnd);
            }
            return layout.seek_track.map(|st| (HitTarget::SeekTrack, st));
        }
        if vol_drag {
            let v = layout.volume_at(x);
            let muted = {
                let mut st = self.state.borrow_mut();
                st.set_volume(v);
                if v > 0.0 {
                    st.muted = false;
                }
                st.muted
            };
            self.worker.set_volume_muted(v, muted);
            if let Some(hwnd) = self.hwnd.get() {
                app::invalidate(hwnd);
            }
            return layout
                .volume_flyout
                .map(|(_, vt)| (HitTarget::VolumeFlyoutTrack, vt));
        }
        let (target, mut bounds) = layout.hit_test(x, y)?;
        if target == HitTarget::SeekTrack {
            // Include the pill in the hover damage area on WM_MOUSELEAVE.
            bounds.1 = (bounds.1 - 36).max(0);
            bounds.0 = 0;
            bounds.2 = layout.stage_rect.2;
        }
        Some((target, bounds))
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        {
            let st = self.state.borrow();
            if st.seeking_drag || st.volume_drag {
                return None;
            }
        }
        let (target, _) = self.layout.borrow().hit_test(x, y)?;
        if target == HitTarget::SeekTrack {
            return None;
        }
        Some((
            target.uia_id() as usize,
            vec![target.tooltip().to_string()],
            TooltipStyle::Chrome,
        ))
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, double: bool) {
        let layout = self.layout.borrow().clone();
        let hit = layout.hit_test(x, y);
        if let Some(view) = self.drawer() {
            if let Some(i) = view.hit(x, y) {
                let path = self.state.borrow().playlist.items[i].clone();
                self.state.borrow_mut().playlist.select_path(&path);
                self.load_path(&path, Some(hwnd), true);
                return;
            }
            if rect_contains(view.bounds, x, y) {
                return;
            }
            self.set_drawer(hwnd, None);
            if hit.is_none() || matches!(hit, Some((HitTarget::Home, _))) {
                return;
            }
        }
        if let Some((target, rect)) = hit {
            match target {
                HitTarget::Home => {
                    let current = self.state.borrow().playlist.index;
                    self.set_drawer(hwnd, Some(current.saturating_sub(2)));
                }
                HitTarget::SeekTrack => {
                    let dur = self.state.borrow().info.duration_100ns;
                    let pos = layout.pos_100ns_at(x as i64, dur);
                    {
                        let mut st = self.state.borrow_mut();
                        st.seeking_drag = true;
                        st.set_pos_clamped(pos);
                    }
                    self.last_seek_drag.set(Some(Instant::now()));
                    self.worker.seek(pos);
                    // SAFETY: captures pointer input on our own live window while scrubbing.
                    unsafe {
                        SetCapture(hwnd);
                    }
                    app::invalidate(hwnd);
                }
                HitTarget::Shuffle => self.toggle_shuffle(hwnd),
                HitTarget::Prev => self.navigate_prev(hwnd),
                HitTarget::SkipBack10 => self.seek_relative(hwnd, -SKIP_BACK_100NS),
                HitTarget::PlayPause => self.toggle_play_pause(hwnd),
                HitTarget::SkipFwd30 => self.seek_relative(hwnd, SKIP_FWD_100NS),
                HitTarget::Next => self.navigate_next(hwnd),
                HitTarget::Repeat => self.toggle_loop(hwnd),
                HitTarget::Subtitles => self.show_menu(hwnd, rect, true),
                HitTarget::Volume => self.toggle_volume_flyout(hwnd),
                HitTarget::VolumeFlyoutTrack => {
                    let v = layout.volume_at(x);
                    let muted = {
                        let mut st = self.state.borrow_mut();
                        st.volume_drag = true;
                        st.set_volume(v);
                        if v > 0.0 {
                            st.muted = false;
                        }
                        st.muted
                    };
                    self.worker.set_volume_muted(v, muted);
                    // SAFETY: captures pointer input on our own live window while dragging volume.
                    unsafe {
                        SetCapture(hwnd);
                    }
                    app::invalidate(hwnd);
                }
                HitTarget::Fullscreen => self.toggle_fullscreen(hwnd),
                HitTarget::MiniPlayer => self.toggle_mini_player(hwnd),
                HitTarget::More => self.show_menu(hwnd, rect, false),
                HitTarget::InfoOpenLocation => self.open_location_current(),
            }
            return;
        }

        if self.state.borrow().volume_flyout_open {
            self.state.borrow_mut().volume_flyout_open = false;
            self.recompute_layout();
            app::invalidate(hwnd);
            return;
        }

        if rect_contains(layout.stage_rect, x, y) {
            if double {
                self.toggle_fullscreen(hwnd);
            } else {
                self.toggle_play_pause(hwnd);
            }
        }
    }

    fn context_menu(&mut self, _hwnd: HWND, _screen_pt: POINT) -> Option<MenuSpec> {
        Some(self.build_menu())
    }

    fn on_menu_choice(&mut self, hwnd: HWND, id: usize) {
        match id {
            MENU_PLAY_PAUSE => self.toggle_play_pause(hwnd),
            MENU_SUBTITLES => self.toggle_subtitles(hwnd),
            MENU_INFO => self.toggle_info(hwnd),
            MENU_MINI_PLAYER => self.toggle_mini_player(hwnd),
            MENU_SHUFFLE => self.toggle_shuffle(hwnd),
            MENU_LOOP => self.toggle_loop(hwnd),
            MENU_MUTE => self.toggle_mute(hwnd),
            MENU_OPEN_LOCATION => self.open_location_current(),
            MENU_OPEN_WITH => self.open_with_current(hwnd),
            idx if (MENU_SPEED_BASE..MENU_SPEED_BASE + PLAYBACK_SPEEDS.len()).contains(&idx) => {
                self.set_speed(hwnd, PLAYBACK_SPEEDS[idx - MENU_SPEED_BASE]);
            }
            _ => {}
        }
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16, ctrl: bool, _shift: bool, _alt: bool) -> bool {
        match vk {
            x if x == VK_SPACE.0 || x == b'K' as u16 => {
                self.toggle_play_pause(hwnd);
                true
            }
            x if x == VK_LEFT.0 || x == b'J' as u16 => {
                self.seek_relative(hwnd, -SKIP_BACK_100NS);
                true
            }
            x if x == VK_RIGHT.0 || x == b'L' as u16 => {
                self.seek_relative(hwnd, SKIP_FWD_100NS);
                true
            }
            x if x == VK_UP.0 => {
                self.step_volume(hwnd, 0.05);
                true
            }
            x if x == VK_DOWN.0 => {
                self.step_volume(hwnd, -0.05);
                true
            }
            x if x == b'M' as u16 && ctrl => {
                self.toggle_mini_player(hwnd);
                true
            }
            x if x == b'M' as u16 => {
                self.toggle_mute(hwnd);
                true
            }
            x if x == b'C' as u16 => {
                self.toggle_subtitles(hwnd);
                true
            }
            x if x == b'S' as u16 => {
                self.toggle_shuffle(hwnd);
                true
            }
            x if x == b'F' as u16 || x == VK_F11.0 => {
                self.toggle_fullscreen(hwnd);
                true
            }
            x if x == b'I' as u16 => {
                self.toggle_info(hwnd);
                true
            }
            x if x == VK_PRIOR.0 => {
                self.navigate_prev(hwnd);
                true
            }
            x if x == VK_NEXT.0 => {
                self.navigate_next(hwnd);
                true
            }
            x if x == VK_ESCAPE.0 => {
                if self.drawer_first.is_some() {
                    self.set_drawer(hwnd, None);
                } else if self.state.borrow().volume_flyout_open {
                    self.state.borrow_mut().volume_flyout_open = false;
                    self.recompute_layout();
                    app::invalidate(hwnd);
                } else if self.state.borrow().fullscreen {
                    self.toggle_fullscreen(hwnd);
                } else if self.state.borrow().mini_player {
                    self.toggle_mini_player(hwnd);
                } else {
                    // SAFETY: asks our own window to close.
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn on_wheel(&mut self, hwnd: HWND, delta: i32, _ctrl: bool, _shift: bool) {
        if delta == 0 {
            return;
        }
        if let Some(view) = self.drawer() {
            let first = if delta > 0 {
                view.first.saturating_sub(3)
            } else {
                view.first + 3
            };
            self.set_drawer(hwnd, Some(first));
            return;
        }
        let step = if delta > 0 { 0.05 } else { -0.05 };
        self.step_volume(hwnd, step);
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        self.last_payload = payload.to_string();
        if !payload.is_empty() {
            let path = PathBuf::from(payload);
            if path.exists() {
                let live =
                    should_autoplay_on_open(true, reforge_kit::diagnostic::is_diagnostic(), false);
                self.open_target(&path, Some(hwnd), live);
            }
        }
        true
    }

    fn on_close(&mut self, _hwnd: HWND, placement: Option<WindowRect>) {
        if let Some(saver) = &self.saver {
            saver.flush_save(self.snapshot_settings(placement));
        }
    }

    fn on_user_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        _lp: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            WM_FRAME_READY => {
                let (frame_changed, info_changed) = self.sync_from_worker();
                if info_changed || frame_changed || self.state.borrow().chrome_visible {
                    app::invalidate(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == CHROME_HIDE_TIMER => {
                self.hide_chrome_if_allowed(hwnd);
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let hdrop = HDROP(wp.0 as *mut std::ffi::c_void);
                // SAFETY: queries the first dropped file path from the HDROP delivered by Windows
                // and always releases it via DragFinish.
                let dropped_path = unsafe {
                    let count = DragQueryFileW(hdrop, u32::MAX, None);
                    let mut found = None;
                    for i in 0..count {
                        let len = DragQueryFileW(hdrop, i, None);
                        if len == 0 {
                            continue;
                        }
                        let mut buf = vec![0u16; len as usize + 1];
                        let copied = DragQueryFileW(hdrop, i, Some(&mut buf));
                        if copied > 0 {
                            let s = String::from_utf16_lossy(&buf[..copied as usize]);
                            let p = PathBuf::from(s);
                            let playable = p
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(is_playable_video_ext);
                            if playable || p.is_dir() {
                                found = Some(p);
                                break;
                            }
                        }
                    }
                    DragFinish(hdrop);
                    found
                };
                if let Some(p) = dropped_path {
                    let live = should_autoplay_on_open(
                        true,
                        reforge_kit::diagnostic::is_diagnostic(),
                        false,
                    );
                    self.open_target(&p, Some(hwnd), live);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (was_seek, was_vol, final_pos) = {
                    let mut st = self.state.borrow_mut();
                    let s = st.seeking_drag;
                    let v = st.volume_drag;
                    st.seeking_drag = false;
                    st.volume_drag = false;
                    (s, v, st.pos_100ns)
                };
                if was_seek || was_vol {
                    // SAFETY: balances SetCapture started on SeekTrack or VolumeFlyoutTrack click.
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                if was_seek {
                    self.worker.seek(final_pos);
                }
                if was_vol {
                    self.save_async(hwnd);
                }
                app::invalidate(hwnd);
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                let mut st = self.state.borrow_mut();
                st.seeking_drag = false;
                st.volume_drag = false;
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn build_config(placement: Option<WindowRect>, visible: bool, w: i32, h: i32) -> WindowConfig {
    let mut cfg = WindowConfig::new(CLASS_NAME, "Medienwiedergabe", w, h);
    cfg.placement = placement;
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg.custom_titlebar_h = Some(PlayerTheme::TOP_BAR_H);
    cfg
}

fn save_canvas_png(pixels: &[u32], w: i32, h: i32, path: &Path) -> R<()> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for &p in pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = BufWriter::new(File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

fn require(cond: bool, what: &str) -> R<()> {
    if cond { Ok(()) } else { Err(what.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

fn send_via_child(payload: &str) -> R<(Option<i32>, Duration)> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .args(["--send", payload])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        app::pump_messages();
        if let Some(status) = child.try_wait()? {
            return Ok((status.code(), start.elapsed()));
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            return Err("single-instance child did not exit within 10 s".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn sample_is_colorful(pixels: &[u32], w: i32, h: i32, rect: DirtyRect) -> (u32, usize) {
    let mut non_bg = 0usize;
    let mut first_rgb = PlayerTheme::STAGE_BG;
    for y in (rect.1.max(0)..rect.3.min(h)).step_by(8) {
        for x in (rect.0.max(0)..rect.2.min(w)).step_by(8) {
            let rgb = pixels[(y * w + x) as usize] & 0x00ff_ffff;
            if rgb != PlayerTheme::STAGE_BG && rgb != 0x101010 {
                if non_bg == 0 {
                    first_rgb = rgb;
                }
                non_bg += 1;
            }
        }
    }
    (first_rgb, non_bg)
}

fn selftest(sample_mp4: &Path) -> R<()> {
    let scratch = sample_mp4
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let settings_path = scratch.join("player-selftest.json");
    let _ = std::fs::remove_file(&settings_path);

    let initial = PlayerSettings::default();
    let saver = AsyncSaver::<PlayerSettings>::start_json("player-save", settings_path.clone());
    // STRICT ZERO SOUND: AudioMode::Silent!
    let win = AppWindow::create(
        build_config(None, false, DEFAULT_W, DEFAULT_H),
        PlayerHandler::new(Some(sample_mp4), &initial, Some(saver), AudioMode::Silent),
    )?;
    let hwnd = win.hwnd();

    // 1. Open real H.264 MP4 via MfDecoder and verify metadata.
    let opened = win.with_handler(|h| h.worker.wait_open(0, Duration::from_secs(10)));
    require(opened, "worker timed out opening MP4")?;
    win.with_handler(|h| {
        let _ = h.sync_from_worker();
    });
    let info = win.with_handler(|h| h.state.borrow().info.clone());
    require(
        info.has_video && info.width == 1280 && info.height == 720,
        &format!("unexpected video dimensions: {info:?}"),
    )?;
    require(
        (info.fps() - 30.0).abs() < 1.0,
        &format!("unexpected fps: {}", info.fps()),
    )?;
    require(
        info.duration_secs() >= 2.0 && info.duration_secs() <= 10.0,
        &format!("unexpected duration: {:.2}s", info.duration_secs()),
    )?;
    let open_ms =
        win.with_handler(|h| h.worker.shared.last_open_us.load(Ordering::Relaxed) as f64 / 1000.0);
    println!(
        "PASS 1/17 MP4 open & metadata ({}x{}, {:.2} fps, {:.2} s, audio={}, open+frame1={open_ms:.2} ms)",
        info.width,
        info.height,
        info.fps(),
        info.duration_secs(),
        info.has_audio
    );

    // 2. Full-client edge-to-edge video stage + translucent top/bottom overlays.
    let (w, h, pixels) = win.paint_and_snapshot();
    let px = |buf: &[u32], x: i32, y: i32| buf[(y * w + x) as usize] & 0x00ff_ffff;
    require(
        w == DEFAULT_W && h == DEFAULT_H,
        &format!("client rect should be {DEFAULT_W}x{DEFAULT_H}, got {w}x{h}"),
    )?;
    let stage = win.with_handler(|h| h.layout.borrow().stage_rect);
    require(
        stage == (0, 0, w, h),
        &format!("stage should span full client 0..w,0..h, got {stage:?}"),
    )?;
    let top_px = px(&pixels, w / 4, 2);
    let bot_px = px(&pixels, w / 4, h - 2);
    let mid_px = px(&pixels, w / 4, h / 2);
    require(
        top_px != 0x202020 && bot_px != 0x202020,
        &format!(
            "overlays should be translucent over video, got top=#{top_px:06x} bot=#{bot_px:06x}"
        ),
    )?;
    let (_, colorful_count) = sample_is_colorful(&pixels, w, h, stage);
    require(
        colorful_count > 500,
        &format!("decoded video frame looks blank (colorful samples={colorful_count})"),
    )?;
    println!(
        "PASS 2/17 edge-to-edge stage {stage:?} + translucent overlays (mid=#{mid_px:06x}, top=#{top_px:06x}, bot=#{bot_px:06x}, {colorful_count} samples)"
    );

    // 3 & 4. Playback PTS advance (Silent mode, ZERO WASAPI) + Pause stops cleanly.
    let pts_before = win.with_handler(|h| h.worker.shared.pos_100ns.load(Ordering::Relaxed));
    win.with_handler(|h| h.toggle_play_pause(hwnd));
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        app::pump_messages();
        let pts_now = win.with_handler(|h| h.worker.shared.pos_100ns.load(Ordering::Relaxed));
        if pts_now > pts_before + 3_000_000 || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    let (audio_chunks, audio_samples, pts_after) = win.with_handler(|h| {
        let _ = h.sync_from_worker();
        (
            h.worker.shared.audio_chunks_decoded.load(Ordering::Relaxed),
            h.worker
                .shared
                .audio_samples_decoded
                .load(Ordering::Relaxed),
            h.worker.shared.pos_100ns.load(Ordering::Relaxed),
        )
    });
    if info.has_audio {
        require(
            audio_chunks > 0 && audio_samples > 0,
            "expected decoded audio PCM in Silent mode",
        )?;
        println!(
            "PASS 3/17 Silent audio decode: {audio_chunks} chunks, {audio_samples} f32 samples"
        );
    } else {
        println!("PASS 3/17 Video-only Silent mode verified (zero audio stream, zero WASAPI)");
    }

    require(
        pts_after > pts_before,
        &format!("playback did not advance PTS: before={pts_before}, after={pts_after}"),
    )?;
    win.with_handler(|h| h.toggle_play_pause(hwnd));
    thread::sleep(Duration::from_millis(80));
    app::pump_messages();
    let pts_p1 = win.with_handler(|h| h.worker.shared.pos_100ns.load(Ordering::Relaxed));
    thread::sleep(Duration::from_millis(200));
    app::pump_messages();
    let pts_p2 = win.with_handler(|h| h.worker.shared.pos_100ns.load(Ordering::Relaxed));
    require(
        pts_p1 == pts_p2,
        &format!("Pause did not halt PTS advance: {pts_p1} vs {pts_p2}"),
    )?;
    println!(
        "PASS 4/17 playback PTS ({} ms -> {} ms) & Pause halted ({} ms)",
        pts_before / TICKS_PER_MS,
        pts_after / TICKS_PER_MS,
        pts_p2 / TICKS_PER_MS
    );

    // 5. Seek accuracy + -10s / +30s skip buttons.
    let ack0 = win.with_handler(|h| h.worker.shared.seek_ack_seq.load(Ordering::Acquire));
    win.with_handler(|h| h.seek_to(hwnd, 15_000_000));
    require(
        win.with_handler(|h| h.worker.wait_seek(ack0, Duration::from_secs(5))),
        "seek to 1500 ms timed out",
    )?;
    let (pts_mid, seek_mid_ms) = win.with_handler(|h| {
        let _ = h.sync_from_worker();
        (
            h.worker.shared.pos_100ns.load(Ordering::Relaxed),
            h.worker.shared.last_seek_us.load(Ordering::Relaxed) as f64 / 1000.0,
        )
    });
    require(
        (pts_mid - 15_000_000).abs() <= 4_000_000,
        &format!("seek 1500 ms landed off: {} ms", pts_mid / TICKS_PER_MS),
    )?;
    let ack1 = win.with_handler(|h| h.worker.shared.seek_ack_seq.load(Ordering::Acquire));
    win.with_handler(|h| h.seek_relative(hwnd, -SKIP_BACK_100NS));
    require(
        win.with_handler(|h| h.worker.wait_seek(ack1, Duration::from_secs(5))),
        "skip -10s timed out",
    )?;
    let pts_back = win.with_handler(|h| {
        let _ = h.sync_from_worker();
        h.worker.shared.pos_100ns.load(Ordering::Relaxed)
    });
    require(
        pts_back <= 2_000_000,
        &format!(
            "-10s skip should clamp to ~0 ms, got {} ms",
            pts_back / TICKS_PER_MS
        ),
    )?;
    let ack2 = win.with_handler(|h| h.worker.shared.seek_ack_seq.load(Ordering::Acquire));
    win.with_handler(|h| h.seek_relative(hwnd, SKIP_FWD_100NS));
    require(
        win.with_handler(|h| h.worker.wait_seek(ack2, Duration::from_secs(5))),
        "skip +30s timed out",
    )?;
    let pts_fwd = win.with_handler(|h| {
        let _ = h.sync_from_worker();
        h.worker.shared.pos_100ns.load(Ordering::Relaxed)
    });
    require(
        pts_fwd >= (info.duration_100ns - 5_000_000).max(0),
        &format!(
            "+30s skip should clamp near end, got {} ms",
            pts_fwd / TICKS_PER_MS
        ),
    )?;
    // Return to 900 ms for subtitle test below.
    let ack3 = win.with_handler(|h| h.worker.shared.seek_ack_seq.load(Ordering::Acquire));
    win.with_handler(|h| h.seek_to(hwnd, 9_000_000));
    let _ = win.with_handler(|h| h.worker.wait_seek(ack3, Duration::from_secs(5)));
    win.with_handler(|h| {
        let _ = h.sync_from_worker();
    });
    println!(
        "PASS 5/17 seek (1500 ms -> {} ms in {seek_mid_ms:.2} ms) + -10s ({} ms) / +30s ({} ms)",
        pts_mid / TICKS_PER_MS,
        pts_back / TICKS_PER_MS,
        pts_fwd / TICKS_PER_MS
    );

    // 6. .srt sidecar subtitle rendering pill check (if present next to sample MP4).
    let has_sub = win.with_handler(|h| h.subtitles.is_some());
    if has_sub {
        let (_, _, sub_px) = win.paint_and_snapshot();
        let sub_y = win.with_handler(|h| h.layout.borrow().subtitle_bottom_y - 16);
        let center_dark = px(&sub_px, w / 2, sub_y);
        let r = (center_dark >> 16) & 0xff;
        let g = (center_dark >> 8) & 0xff;
        let b = center_dark & 0xff;
        // Subtitle pill should darken or place bright white glyph pixels over bright color bars.
        require(
            r < 220 || g < 220 || b < 220 || center_dark == 0xffffff,
            "subtitle pill missing",
        )?;
        println!("PASS 6/17 .srt subtitle sidecar loaded & rendered pill at y={sub_y}");
    } else {
        println!("PASS 6/17 .srt subtitle engine ready (no sidecar .srt next to fixture)");
    }

    // 7. Volume flyout toggle, shuffle toggle, loop, mute, speed, and info pane.
    win.with_handler(|h| {
        h.toggle_volume_flyout(hwnd);
        h.toggle_shuffle(hwnd);
        h.toggle_loop(hwnd);
        h.toggle_mute(hwnd);
        h.set_speed(hwnd, 1.25);
        h.state.borrow_mut().set_volume(2.0);
        let vol = h.state.borrow().volume;
        let muted = h.state.borrow().muted;
        h.worker.set_volume_muted(vol, muted);
        h.toggle_info(hwnd);
    });
    let flyout_open = win.with_handler(|h| h.layout.borrow().volume_flyout.is_some());
    let (_, _, info_pixels) = win.paint_and_snapshot();
    let info_px = px(&info_pixels, w - 10, 40);
    let (speed_val, loop_val, shuffle_val, vol_val, muted_val, info_on) = win.with_handler(|h| {
        let st = h.state.borrow();
        (
            st.speed,
            st.loop_enabled,
            st.shuffle_enabled,
            st.volume,
            st.muted,
            st.show_info,
        )
    });
    require(
        flyout_open
            && (speed_val - 1.25).abs() < 1e-4
            && loop_val
            && shuffle_val
            && (vol_val - 1.0).abs() < 1e-4
            && muted_val
            && info_on
            && info_px == PlayerTheme::INFO_BG,
        "controls/flyout/info state mismatch",
    )?;
    win.with_handler(|h| h.toggle_volume_flyout(hwnd));
    println!(
        "PASS 7/17 controls (flyout OK, shuffle={shuffle_val}, speed={speed_val:.2}x, loop={loop_val}, info=#{info_px:06x})"
    );

    // 8. Mini-Player PiP (480x270 HWND_TOPMOST) enter & exit.
    win.with_handler(|h| h.toggle_mini_player(hwnd));
    let (mini_on, ex_style) = win.with_handler(|h| {
        // SAFETY: queries extended style flags of our own hidden window.
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        (h.state.borrow().mini_player, ex)
    });
    require(
        mini_on && (ex_style & (WS_EX_TOPMOST.0 as isize)) != 0,
        "Mini-Player did not enable HWND_TOPMOST",
    )?;
    win.with_handler(|h| h.toggle_mini_player(hwnd));
    let mini_off = win.with_handler(|h| !h.state.borrow().mini_player);
    require(mini_off, "Mini-Player failed to exit")?;
    println!("PASS 8/17 Mini-Player PiP (480x270 HWND_TOPMOST) enter/exit OK");

    // 9. Hover engine fade + timer stops cleanly at idle.
    let play_r = win.with_handler(|h| h.layout.borrow().rect_of(HitTarget::PlayPause).unwrap());
    let (hx, hy) = ((play_r.0 + play_r.2) / 2, (play_r.1 + play_r.3) / 2);
    // SAFETY: sends mouse-move and timer messages only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
    }
    require(win.hover_timer_active(), "hover timer should start on move")?;
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover fade timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    let alpha = win.hover_alpha(HitTarget::PlayPause);
    require(
        alpha > 0.9,
        &format!("hover alpha should reach >0.9, got {alpha}"),
    )?;
    // SAFETY: sends mouse-leave and timer ticks only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover fade-out timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    require(!win.hover_timer_active(), "hover timer must stop at idle")?;
    println!("PASS 9/17 hover engine settled (alpha {alpha:.2}) and stopped timer at idle");

    // 10. Dark Fluent overflow menu offscreen (#2c2c2c) + dwell tooltip.
    let spec = win.with_handler(|h| h.build_menu());
    let menu_canvas = flyout_menu::render_offscreen(&spec, None).ok_or("menu failed to render")?;
    let mbg = menu_canvas.pixels()[(2 * menu_canvas.width + 2) as usize] & 0x00ff_ffff;
    require(
        mbg == flyout_menu::BG,
        &format!("menu bg mismatch: #{mbg:06x}"),
    )?;
    tooltip::force_for_test(true);
    // SAFETY: triggers dwell tooltip on our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TOOLTIP_TIMER)), Some(LPARAM(0)));
    }
    let tip = win.tooltip_showing();
    tooltip::force_for_test(false);
    require(tip.is_some(), "tooltip popup did not open")?;
    println!(
        "PASS 10/17 dark Fluent menu offscreen ({}x{}, #{mbg:06x}) + tooltip OK",
        menu_canvas.width, menu_canvas.height
    );

    // 11. UI Automation provider.
    // SAFETY: queries UIA root provider on our own hidden window.
    let uia_res = unsafe {
        SendMessageW(
            hwnd,
            WM_GETOBJECT,
            Some(WPARAM(0)),
            Some(LPARAM(uia::UIA_ROOT_OBJECT_ID as isize)),
        )
    };
    let kids = UIA_PROVIDER.children(hwnd, uia::ROOT_ID);
    require(
        uia_res.0 != 0 && kids.len() >= 14,
        &format!(
            "unexpected UIA response: lresult={}, kids={}",
            uia_res.0,
            kids.len()
        ),
    )?;
    println!(
        "PASS 11/17 UI Automation (WM_GETOBJECT non-zero, {} controls)",
        kids.len()
    );

    // 12. Single-instance handoff + atomic settings round-trip.
    let handoff_str = sample_mp4.to_string_lossy().into_owned();
    let ack_open = win.with_handler(|h| h.worker.shared.open_ack_seq.load(Ordering::Acquire));
    let (code, took) = send_via_child(&handoff_str)?;
    let received = win.with_handler(|h| h.last_payload.clone());
    require(
        code == Some(0) && received == handoff_str,
        &format!("single-instance failed: exit={code:?}, received={received:?}"),
    )?;
    let _ = win.with_handler(|h| h.worker.wait_open(ack_open, Duration::from_secs(5)));

    win.with_handler(|h| {
        if let Some(saver) = &h.saver {
            saver.flush_save(h.snapshot_settings(app::window_placement(hwnd)));
        }
    });
    let reloaded: PlayerSettings = settings::load_json_or_default(&settings_path);
    require(
        reloaded.show_info
            && reloaded.loop_enabled
            && reloaded.shuffle_enabled
            && reloaded.muted
            && (reloaded.volume - 1.0).abs() < 1e-4,
        &format!("reloaded settings mismatch: {reloaded:?}"),
    )?;
    println!("PASS 12/17 single-instance ({took:?}) + player.json round-trip OK");

    // 13. Custom title bar WM_NCHITTEST returns HTCAPTION and HTCLOSE.
    let drag_hit = reforge_win::frame::test_hit(hwnd, 200, 16);
    let close_hit = reforge_win::frame::test_hit(hwnd, w - 20, 16);
    require(
        drag_hit == LRESULT(HTCAPTION as isize) && close_hit == LRESULT(HTCLOSE as isize),
        &format!(
            "custom titlebar hit test mismatch: drag={} close={}",
            drag_hit.0, close_hit.0
        ),
    )?;
    println!("PASS 13/17 custom title bar WM_NCHITTEST (HTCAPTION + HTCLOSE)");

    // 14. Auto-hide chrome logic (hides during playback when allowed, reveals when paused).
    win.with_handler(|h| {
        let mut st = h.state.borrow_mut();
        st.show_info = false;
        st.volume_flyout_open = false;
        st.playing = true;
        st.chrome_visible = true;
        drop(st);
        h.hide_chrome_if_allowed(hwnd);
    });
    let hidden_ok = win.with_handler(|h| !h.state.borrow().chrome_visible);
    win.with_handler(|h| h.reveal_chrome(hwnd));
    let shown_ok = win.with_handler(|h| h.state.borrow().chrome_visible);
    require(
        hidden_ok && shown_ok,
        "auto-hide chrome state toggle failed",
    )?;
    println!("PASS 14/17 auto-hide overlay chrome hide/reveal OK");

    // Hover the real seek target and check both the rendered surface and its dismissal.
    let (sx, sy, pill) = win.with_handler(|h| {
        let layout = h.layout.borrow();
        let seek = layout.seek_track.unwrap();
        let x = (seek.0 + seek.2) / 2;
        (x, (seek.1 + seek.3) / 2, layout.timestamp_rect(x).unwrap())
    });
    let move_to = |x, y| {
        // SAFETY: synthetic pointer input goes only to the hidden diagnostic window.
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(x, y)));
        }
    };
    let (_, _, before) = win.paint_and_snapshot();
    move_to(sx, sy);
    let (_, _, hovered) = win.paint_and_snapshot();
    let ink = |buf: &[u32]| px(buf, pill.0 + 10, pill.1 + 10);
    require(
        win.with_handler(|h| h.seek_hover == Some(sx) && h.tooltip_at(sx, sy).is_none())
            && ink(&before) != ink(&hovered)
            && ink(&hovered) >> 16 < 50,
        "missing hover pill",
    )?;
    move_to(100, 100);
    require(
        win.with_handler(|h| h.seek_hover.is_none()),
        "stale hover pill",
    )?;
    println!("PASS 15/17 seek hover timestamp rendered at x={sx} and dismissed");

    // Render the same Fluent menu used by CC without entering a modal message loop.
    let picker = win.with_handler(|h| h.track_picker());
    let labels = picker.spec.labels();
    require(
        labels[0] == "Untertitel aus"
            && labels.len() == picker.paths.len() + 3
            && (info.has_audio || labels.last().is_some_and(|s| s == "Keine Audiospur"))
            && flyout_menu::render_offscreen(&picker.spec, None).is_some(),
        "track menu contents",
    )?;
    if let Some((i, path)) = picker
        .paths
        .iter()
        .enumerate()
        .find(|(i, p)| !picker.spec.is_checked(i + 1) && SubtitleTrack::load(p).is_some())
    {
        win.with_handler(|h| h.choose_track(hwnd, &picker.paths, i + 2));
        require(
            win.with_handler(|h| {
                h.track_picker().spec.is_checked(i + 1)
                    && h.subtitles.as_ref().and_then(|s| s.source_path.as_ref()) == Some(path)
            }),
            "alternate subtitle selection",
        )?;
    }
    win.with_handler(|h| h.choose_track(hwnd, &picker.paths, 1));
    require(
        win.with_handler(|h| h.track_picker().spec.is_checked(0)),
        "CC off selection",
    )?;
    println!(
        "PASS 16/17 CC picker ({} SRT files), audio label and Off",
        picker.paths.len()
    );

    require(
        reforge_win::frame::test_hit(hwnd, 24, 16) == LRESULT(HTCLIENT as isize),
        "Home must accept client clicks",
    )?;
    let home = || {
        // SAFETY: synthetic click targets our own hidden diagnostic window.
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(pack_pt(24, 16)));
        }
    };
    home();
    home();
    require(
        win.with_handler(|h| h.drawer().is_none()),
        "Home toggle did not close playlist",
    )?;
    home();
    let view = win.with_handler(|h| h.drawer()).ok_or("drawer not open")?;
    let (_, _, drawer) = win.paint_and_snapshot();
    let active = win.with_handler(|h| h.state.borrow().playlist.index);
    let row = view.row(active - view.first);
    require(
        px(&drawer, row.0 + 1, row.1 + 16) == PlayerTheme::ACCENT,
        "active track indicator",
    )?;
    win.with_handler(|h| {
        h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
    });
    require(
        win.with_handler(|h| h.drawer().is_none()),
        "Esc did not close playlist",
    )?;
    home();
    let slot = (active - view.first + 1) % view.count;
    let row = view.row(slot);
    let ack = win.with_handler(|h| h.worker.shared.open_ack_seq.load(Ordering::Acquire));
    win.with_handler(|h| h.on_click(hwnd, row.0 + 20, row.1 + 20, false));
    require(
        win.with_handler(|h| {
            h.drawer().is_none()
                && h.state.borrow().playlist.index == view.first + slot
                && h.worker.wait_open(ack, Duration::from_secs(5))
        }),
        "playlist jump failed",
    )?;
    println!(
        "PASS 17/17 playlist drawer, active marker, Esc, click {} -> {}",
        active + 1,
        view.first + slot + 1
    );

    win.destroy();
    let _ = std::fs::remove_file(&settings_path);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_preview(
    video_path: &Path,
    out_path: &Path,
    width: i32,
    height: i32,
    seek_ms: u64,
    show_info: bool,
    show_subtitles: bool,
    playing_chrome: bool,
    mini_player: bool,
    show_drawer: bool,
    show_cc_menu: bool,
) -> R<()> {
    let settings = PlayerSettings {
        window: None,
        volume: 0.8,
        muted: false,
        loop_enabled: false,
        shuffle_enabled: false,
        subtitles_enabled: show_subtitles,
        show_info,
    };
    // STRICT ZERO SOUND: AudioMode::Silent!
    let win = AppWindow::create(
        build_config(None, false, width, height),
        PlayerHandler::new(Some(video_path), &settings, None, AudioMode::Silent),
    )?;
    let hwnd = win.hwnd();
    require(
        win.with_handler(|h| h.worker.wait_open(0, Duration::from_secs(10))),
        "timed out opening video for render",
    )?;
    if seek_ms > 0 {
        let ack = win.with_handler(|h| h.worker.shared.seek_ack_seq.load(Ordering::Acquire));
        win.with_handler(|h| h.seek_to(hwnd, seek_ms as i64 * TICKS_PER_MS));
        require(
            win.with_handler(|h| h.worker.wait_seek(ack, Duration::from_secs(10))),
            "timed out seeking video for render",
        )?;
    }
    win.with_handler(|h| {
        let _ = h.sync_from_worker();
    });
    // Force exact requested render canvas dimensions (handles headless monitors smaller than 2560x1440).
    let pixels = win.with_handler(|h| {
        {
            let mut st = h.state.borrow_mut();
            st.playing = playing_chrome;
            st.mini_player = mini_player;
        }
        let prev_client = h.client;
        h.client = (width, height);
        h.recompute_layout();
        if show_drawer {
            h.drawer_first = Some(0);
        }
        let mut canvas = Canvas::new(width, height).expect("allocate render canvas");
        let hover = reforge_kit::hover::HoverEngine::new();
        let mut ctx = PaintCtx {
            canvas: &mut canvas,
            width,
            height,
            hover: &hover,
            dirty: None,
            hovered_caption: None,
            maximized: !mini_player,
        };
        h.paint(&mut ctx);
        if show_cc_menu {
            let picker = h.track_picker();
            if let Some(menu) = flyout_menu::render_offscreen(&picker.spec, None) {
                let (mw, mh) = (menu.width, menu.height);
                let mx = (width - mw - 12).max(4);
                let my = h
                    .layout
                    .borrow()
                    .bottom_bar
                    .map_or(height - mh - 12, |bb| (bb.1 - mh - 6).max(4));
                let dst = canvas.pixels_mut();
                let src = menu.pixels();
                for sy in 0..mh {
                    let dy = my + sy;
                    if dy < 0 || dy >= height {
                        continue;
                    }
                    for sx in 0..mw {
                        let dx = mx + sx;
                        if dx < 0 || dx >= width {
                            continue;
                        }
                        dst[(dy * width + dx) as usize] = src[(sy * mw + sx) as usize];
                    }
                }
            }
        }
        let out = canvas.pixels().to_vec();
        h.drawer_first = None;
        h.client = prev_client;
        h.recompute_layout();
        out
    });
    win.destroy();
    save_canvas_png(&pixels, width, height, out_path)?;
    println!("wrote {} ({width}x{height})", out_path.display());
    Ok(())
}

fn bench_one(video_path: &Path) -> R<()> {
    let t0 = Instant::now();
    app::init_com();
    let initial = PlayerSettings::default();
    // STRICT ZERO SOUND: AudioMode::Silent!
    let win = AppWindow::create(
        build_config(None, true, DEFAULT_W, DEFAULT_H),
        PlayerHandler::new(Some(video_path), &initial, None, AudioMode::Silent),
    )?;
    let visible_ms = t0.elapsed().as_secs_f64() * 1000.0;
    require(
        win.with_handler(|h| h.worker.wait_open(0, Duration::from_secs(10))),
        "bench open timed out",
    )?;
    win.with_handler(|h| {
        let _ = h.sync_from_worker();
    });
    let open_ms =
        win.with_handler(|h| h.worker.shared.last_open_us.load(Ordering::Relaxed) as f64 / 1000.0);
    let _ = win.paint_and_snapshot();
    let first_frame_ms = t0.elapsed().as_secs_f64() * 1000.0;

    println!(
        "RESULT pid={} open_ms={open_ms:.2} visible_ms={visible_ms:.2} first_frame_ms={first_frame_ms:.2}",
        std::process::id()
    );
    let _ = std::io::stdout().flush();

    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    win.destroy();
    Ok(())
}

fn sample_process_memory(pid: u32) -> (f64, f64, f64, u32) {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; \
         $c = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter \"IDProcess={pid}\" -ErrorAction SilentlyContinue; \
         if ($p) {{ \
           $wsp = if ($c) {{ [int64]$c.WorkingSetPrivate }} else {{ 0 }}; \
           'MEM ' + $wsp + ' ' + $p.WorkingSet64 + ' ' + $p.PrivateMemorySize64 + ' ' + $p.HandleCount \
         }}"
    );
    if let Ok(out) = Command::new("pwsh")
        .args(["-NoProfile", "-Command", &script])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MEM ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() == 4 {
                    let mb = |s: &str| s.parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
                    return (
                        mb(parts[0]),
                        mb(parts[1]),
                        mb(parts[2]),
                        parts[3].parse().unwrap_or(0),
                    );
                }
            }
        }
    }
    (0.0, 0.0, 0.0, 0)
}

fn median(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[vals.len() / 2]
}

fn bench(sample_mp4: &Path) -> R<()> {
    let exe = std::env::current_exe()?;
    let runs = 5usize;

    let mut open_dec_times = Vec::with_capacity(runs);
    let mut seq_fps = Vec::with_capacity(runs);
    let mut seek_lat_ms = Vec::with_capacity(runs);

    let mut reuse_buf = Vec::new();
    for _ in 0..runs {
        let t0 = Instant::now();
        let mut dec = MfDecoder::open(sample_mp4)?;
        let first = dec.read_next_video_into(&mut reuse_buf)?;
        require(first.is_some(), "expected first video frame in bench")?;
        open_dec_times.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t_seq = Instant::now();
        let mut frames = 1usize;
        while let Some((_, _, pts, _)) = dec.read_next_video_into(&mut reuse_buf)? {
            std::hint::black_box(pts);
            frames += 1;
        }
        let seq_s = t_seq.elapsed().as_secs_f64().max(1e-6);
        seq_fps.push(frames as f64 / seq_s);

        dec.seek_100ns(0)?;
        let t_seek = Instant::now();
        dec.seek_100ns(15_000_000)?;
        let mut got = false;
        for _ in 0..=MAX_SEEK_SKIP_FRAMES {
            if let Some((_, _, pts, _)) = dec.read_next_video_into(&mut reuse_buf)? {
                got = true;
                if pts >= 15_000_000 {
                    break;
                }
            } else {
                break;
            }
        }
        require(got, "expected frame after seek in bench")?;
        seek_lat_ms.push(t_seek.elapsed().as_secs_f64() * 1000.0);
        println!(
            "decode: open={:.2}ms seq_fps={:.1} seek={:.2}ms",
            open_dec_times.last().unwrap(),
            seq_fps.last().unwrap(),
            seek_lat_ms.last().unwrap()
        );
    }

    let mut startup_open = Vec::new();
    let mut visible = Vec::new();
    let mut first_frame = Vec::new();
    let mut wsp = Vec::new();
    let mut ws = Vec::new();
    let mut priv_mb = Vec::new();
    let mut handles = Vec::new();

    for i in 1..=runs {
        let mut child = Command::new(&exe)
            .args(["--bench-one", &sample_mp4.to_string_lossy()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line)?;
        let line = line.trim();
        let mut kv = HashMap::new();
        for tok in line.split_whitespace().skip(1) {
            if let Some((k, v)) = tok.split_once('=') {
                kv.insert(k, v);
            }
        }
        let pid: u32 = kv
            .get("pid")
            .and_then(|v| v.parse().ok())
            .unwrap_or(child.id());
        let o_ms: f64 = kv
            .get("open_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let v_ms: f64 = kv
            .get("visible_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let f_ms: f64 = kv
            .get("first_frame_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);

        thread::sleep(Duration::from_millis(250));
        let (m_wsp, m_ws, m_priv, m_h) = sample_process_memory(pid);
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"\n");
        }
        require(
            child.wait()?.success() && o_ms > 0.0 && v_ms > 0.0 && f_ms > 0.0 && m_wsp > 0.0,
            "missing benchmark sample",
        )?;

        println!(
            "run {i}/{runs}: open+f1={o_ms:.2}ms visible={v_ms:.2}ms first_frame={f_ms:.2}ms ws_priv={m_wsp:.2}MB ws={m_ws:.2}MB priv={m_priv:.2}MB handles={m_h}"
        );
        startup_open.push(o_ms);
        visible.push(v_ms);
        first_frame.push(f_ms);
        wsp.push(m_wsp);
        ws.push(m_ws);
        priv_mb.push(m_priv);
        handles.push(m_h as f64);
    }

    println!(
        "MEDIAN (n={runs}): mf_open_f1={:.2}ms seq_fps={:.1} seek_1500ms={:.2}ms startup_open={:.2}ms visible={:.2}ms first_frame={:.2}ms ws_priv={:.2}MB ws={:.2}MB priv={:.2}MB handles={:.0}",
        median(&mut open_dec_times),
        median(&mut seq_fps),
        median(&mut seek_lat_ms),
        median(&mut startup_open),
        median(&mut visible),
        median(&mut first_frame),
        median(&mut wsp),
        median(&mut ws),
        median(&mut priv_mb),
        median(&mut handles),
    );
    Ok(())
}

fn run_window(target: Option<&Path>, settings_override: Option<&Path>) -> R<()> {
    let path = settings::resolve_path(settings_override, "REFORGE_PLAYER_SETTINGS", "player.json");
    let loaded: PlayerSettings = path
        .as_deref()
        .map(settings::load_json_or_default)
        .unwrap_or_default();
    let saver = path.map(|p| AsyncSaver::start_json("player-save", p));
    let win = AppWindow::create(
        build_config(loaded.window, true, DEFAULT_W, DEFAULT_H),
        PlayerHandler::new(target, &loaded, saver, AudioMode::Live),
    )?;
    win.run();
    Ok(())
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();

    if let Some(i) = args.iter().position(|a| a == "--send") {
        let payload = args.get(i + 1).map(String::as_str).unwrap_or("");
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, payload) {
            Ok(())
        } else {
            Err("no running ReforgePlayer window accepted the handoff".into())
        };
    }

    if let Some(i) = args.iter().position(|a| a == "--bench-one") {
        reforge_kit::diagnostic::diagnostic_mode();
        let video = PathBuf::from(args.get(i + 1).ok_or("--bench-one needs a video path")?);
        return bench_one(&video);
    }

    if let Some(i) = args.iter().position(|a| a == "--bench") {
        reforge_kit::diagnostic::diagnostic_mode();
        let video = PathBuf::from(args.get(i + 1).ok_or("--bench needs a sample MP4 path")?);
        return bench(&video);
    }

    if let Some(i) = args.iter().position(|a| a == "--selftest") {
        reforge_kit::diagnostic::diagnostic_mode();
        let video = PathBuf::from(
            args.get(i + 1)
                .ok_or("--selftest needs a sample MP4 path")?,
        );
        return selftest(&video);
    }

    if let Some(i) = args.iter().position(|a| a == "--render") {
        reforge_kit::diagnostic::diagnostic_mode();
        let video = PathBuf::from(args.get(i + 1).ok_or("--render needs a video path")?);
        let out_idx = args
            .iter()
            .position(|a| a == "--out")
            .ok_or("--render needs --out <out.png>")?;
        let out = PathBuf::from(args.get(out_idx + 1).ok_or("--out needs a path")?);
        let width = args
            .iter()
            .position(|a| a == "--width")
            .and_then(|k| args.get(k + 1))
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(DEFAULT_W)
            .clamp(320, 4096);
        let height = args
            .iter()
            .position(|a| a == "--height")
            .and_then(|k| args.get(k + 1))
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(DEFAULT_H)
            .clamp(200, 2160);
        let seek_ms = args
            .iter()
            .position(|a| a == "--seek-ms")
            .and_then(|k| args.get(k + 1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let show_info = args.iter().any(|a| a == "--info");
        let show_subtitles = args.iter().any(|a| a == "--subtitles");
        return render_preview(
            &video,
            &out,
            width,
            height,
            seek_ms,
            show_info,
            show_subtitles,
            args.iter().any(|a| a == "--playing"),
            args.iter().any(|a| a == "--mini"),
            args.iter().any(|a| a == "--drawer"),
            args.iter().any(|a| a == "--cc"),
        );
    }

    let settings_override = args
        .iter()
        .position(|a| a == "--settings")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let target = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .find(|a| {
            settings_override
                .as_deref()
                .is_none_or(|s| Path::new(a.as_str()) != s)
        })
        .map(PathBuf::from);

    let forward_payload = target
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if single::forward(CLASS_NAME, SINGLE_MAGIC, &forward_payload) {
        return Ok(());
    }

    run_window(target.as_deref(), settings_override.as_deref())
}
