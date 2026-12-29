//! Windows Media Foundation video/audio decoding and WASAPI audio output.
//!
//! Portable types and pixel/audio helpers (`AudioMode`, `MediaInfo`, `VideoFrame`, `AudioChunk`,
//! `nv12_to_bgra`, `rgb32_to_bgra`, `scale_pcm_f32`, `is_playable_video_ext`, `format_time_100ns`)
//! compile and are unit-tested on every host. On Windows, `MfDecoder` wraps Media Foundation's
//! `IMFSourceReader` and `WasapiOutput` renders interleaved 32-bit float PCM through shared-mode
//! WASAPI with automatic format conversion.

use crate::image_io::DecodedImage;

/// Controls whether decoded audio is sent to the default output device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioMode {
    /// Open the default WASAPI render endpoint and play decoded audio.
    #[default]
    Live,
    /// Decode audio streams without opening any audio device (zero speaker output).
    Silent,
}

/// Stream metadata reported by a media decoder after opening a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_100ns: i64,
    pub has_video: bool,
    pub has_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub format_label: String,
}

impl MediaInfo {
    /// Video frame rate in frames per second, or `0.0` when unknown.
    pub fn fps(&self) -> f64 {
        if self.fps_num == 0 || self.fps_den == 0 {
            0.0
        } else {
            f64::from(self.fps_num) / f64::from(self.fps_den)
        }
    }

    /// Media duration in seconds, or `0.0` when unknown.
    pub fn duration_secs(&self) -> f64 {
        if self.duration_100ns <= 0 {
            0.0
        } else {
            self.duration_100ns as f64 / 10_000_000.0
        }
    }
}

/// One decoded video frame in top-down opaque `0xFFRRGGBB` format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    pub image: DecodedImage,
    pub pts_100ns: i64,
    pub duration_100ns: i64,
}

/// One decoded chunk of interleaved 32-bit float PCM audio.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub pts_100ns: i64,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Returns `true` for video file extensions supported by the player.
/// Comparison is ASCII case-insensitive and ignores any leading dot.
pub fn is_playable_video_ext(ext: &str) -> bool {
    let clean = ext.trim_start_matches('.');
    matches!(
        clean.to_ascii_lowercase().as_str(),
        "mp4"
            | "m4v"
            | "mkv"
            | "mov"
            | "avi"
            | "wmv"
            | "webm"
            | "mpg"
            | "mpeg"
            | "ts"
            | "m2ts"
            | "3gp"
            | "3g2"
            | "asf"
            | "flv"
    )
}

/// Format a timestamp or duration in 100-nanosecond ticks as `M:SS` or `H:MM:SS`.
/// Negative values are clamped to `0:00`.
pub fn format_time_100ns(t_100ns: i64) -> String {
    let total_secs = (t_100ns.max(0) / 10_000_000) as u64;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Format a timestamp or duration in 100-nanosecond ticks as zero-padded `HH:MM:SS`
/// matching stock Windows 11 Media Player (`00:00:00`, `00:00:05`, `01:02:05`).
pub fn format_time_hms_100ns(t_100ns: i64) -> String {
    let total_secs = (t_100ns.max(0) / 10_000_000) as u64;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// Convert an NV12 frame (limited-range BT.709 Y plane followed by interleaved Cb/Cr plane) into
/// `out` as top-down opaque `0xFFRRGGBB` pixels, reusing `out`'s allocation when already sized.
///
/// Returns `false` if dimensions or stride are invalid or if `nv12` does not contain all Y rows.
pub fn nv12_to_bgra_into(
    nv12: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    out: &mut Vec<u32>,
) -> bool {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || stride < w {
        out.clear();
        return false;
    }
    let Some(pixel_count) = w.checked_mul(h) else {
        out.clear();
        return false;
    };
    let Some(y_plane_bytes) = h.checked_mul(stride) else {
        out.clear();
        return false;
    };
    let Some(min_y_bytes) = (h - 1).checked_mul(stride).and_then(|n| n.checked_add(w)) else {
        out.clear();
        return false;
    };
    if nv12.len() < min_y_bytes {
        out.clear();
        return false;
    }

    let uv_plane = if y_plane_bytes < nv12.len() {
        &nv12[y_plane_bytes..]
    } else {
        &[]
    };

    out.clear();
    out.reserve(pixel_count);
    for y in 0..h {
        let y_row_start = y * stride;
        let y_row = &nv12[y_row_start..y_row_start + w];
        let uv_row_start = (y / 2).saturating_mul(stride);
        let uv_row = if uv_row_start < uv_plane.len() {
            &uv_plane[uv_row_start..]
        } else {
            &[]
        };

        for (x, &y_sample) in y_row.iter().enumerate() {
            let uv_idx = (x / 2) * 2;
            let u_sample = uv_row.get(uv_idx).copied().unwrap_or(128);
            let v_sample = uv_row.get(uv_idx + 1).copied().unwrap_or(128);

            // BT.709 limited-range YCbCr to RGB using 10-bit fixed-point math.
            let c = i32::from(y_sample) - 16;
            let d = i32::from(u_sample) - 128;
            let e = i32::from(v_sample) - 128;

            let y_scaled = 1192 * c + 512;
            let r = ((y_scaled + 1836 * e) >> 10).clamp(0, 255) as u32;
            let g = ((y_scaled - 218 * d - 546 * e) >> 10).clamp(0, 255) as u32;
            let b = ((y_scaled + 2163 * d) >> 10).clamp(0, 255) as u32;

            out.push(0xFF00_0000 | (r << 16) | (g << 8) | b);
        }
    }
    true
}

/// Convert an NV12 frame into a newly allocated `Vec<u32>` of opaque `0xFFRRGGBB` pixels.
pub fn nv12_to_bgra(nv12: &[u8], width: u32, height: u32, stride: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let _ = nv12_to_bgra_into(nv12, width, height, stride, &mut out);
    out
}

/// Convert a 32-bit BGRX/BGRA buffer into `out` as top-down opaque `0xFFRRGGBB` pixels,
/// reusing `out`'s existing allocation whenever possible.
///
/// Supports both positive (top-down) and negative (bottom-up) strides.
pub fn rgb32_to_bgra_into(
    src: &[u8],
    width: u32,
    height: u32,
    stride: isize,
    out: &mut Vec<u32>,
) -> bool {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || stride == 0 {
        out.clear();
        return false;
    }
    let abs_stride = stride.unsigned_abs();
    let Some(row_bytes) = w.checked_mul(4) else {
        out.clear();
        return false;
    };
    if abs_stride < row_bytes {
        out.clear();
        return false;
    }
    let Some(pixel_count) = w.checked_mul(h) else {
        out.clear();
        return false;
    };
    let Some(min_bytes) = (h - 1)
        .checked_mul(abs_stride)
        .and_then(|n| n.checked_add(row_bytes))
    else {
        out.clear();
        return false;
    };
    if src.len() < min_bytes {
        out.clear();
        return false;
    }

    out.clear();
    out.reserve(pixel_count);
    let bottom_up = stride < 0;
    for y in 0..h {
        let src_y = if bottom_up { h - 1 - y } else { y };
        let start = src_y * abs_stride;
        let row = &src[start..start + row_bytes];
        for px in row.as_chunks::<4>().0 {
            let b = u32::from(px[0]);
            let g = u32::from(px[1]);
            let r = u32::from(px[2]);
            out.push(0xFF00_0000 | (r << 16) | (g << 8) | b);
        }
    }
    true
}

/// Convert a 32-bit BGRX/BGRA buffer into a newly allocated `Vec<u32>` of opaque `0xFFRRGGBB`.
pub fn rgb32_to_bgra(src: &[u8], width: u32, height: u32, stride: isize) -> Vec<u32> {
    let mut out = Vec::new();
    let _ = rgb32_to_bgra_into(src, width, height, stride, &mut out);
    out
}

/// Apply volume scaling and muting to interleaved 32-bit float PCM samples.
///
/// Volume is clamped to `0.0..=1.0`. Non-finite values, non-positive volume, or `muted == true`
/// write `0.0` into `dst`.
pub fn scale_pcm_f32(src: &[f32], dst: &mut [f32], volume: f32, muted: bool) {
    let gain = if muted || !volume.is_finite() {
        0.0
    } else {
        volume.clamp(0.0, 1.0)
    };
    if gain == 0.0 {
        for out in dst.iter_mut().take(src.len()) {
            *out = 0.0;
        }
    } else {
        for (&s, out) in src.iter().zip(dst.iter_mut()) {
            *out = s * gain;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Windows Media Foundation decoder & WASAPI audio renderer
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::{
        AudioChunk, MediaInfo, VideoFrame, nv12_to_bgra_into, rgb32_to_bgra_into, scale_pcm_f32,
    };
    use crate::image_io::{DecodedImage, MAX_DIMENSION};
    use std::path::Path;
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::Media::MediaFoundation::{
        IMF2DBuffer, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSourceReader,
        MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_PD_DURATION,
        MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_STREAMTICK, MF_VERSION,
        MFAudioFormat_Float, MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL,
        MFGetStrideForBitmapInfoHeader, MFMediaType_Audio, MFMediaType_Video, MFSTARTUP_NOSOCKET,
        MFShutdown, MFStartup, MFVideoFormat_NV12, MFVideoFormat_RGB32,
    };
    use windows::Win32::Media::Multimedia::{
        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::core::{GUID, Interface, PCWSTR};

    const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    const AUDIO_STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    const MEDIA_SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
    const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
    const FLAG_EOS: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;
    const FLAG_TYPE_CHANGED: u32 = MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32;
    const FLAG_STREAM_TICK: u32 = MF_SOURCE_READERF_STREAMTICK.0 as u32;
    const MAX_EMPTY_TICKS: usize = 256;
    const WASAPI_BUFFER_100NS: i64 = 2_000_000; // 200 ms

    fn path_to_wide(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn format_label_from_path(path: &Path) -> String {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.trim_start_matches('.').to_ascii_uppercase())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "VIDEO".to_string())
    }

    fn unpack_u64(val: u64) -> (u32, u32) {
        ((val >> 32) as u32, (val & 0xFFFF_FFFF) as u32)
    }

    fn default_channel_mask(channels: u16) -> u32 {
        match channels {
            1 => 0x0004, // FC
            2 => 0x0003, // FL | FR
            3 => 0x0007, // FL | FR | FC
            4 => 0x0033, // FL | FR | BL | BR
            5 => 0x0037, // FL | FR | FC | BL | BR
            6 => 0x003F, // 5.1
            7 => 0x013F, // 6.1
            8 => 0x063F, // 7.1
            _ => 0,
        }
    }

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, String> {
            // SAFETY: CoInitializeEx initializes COM on the calling thread with no reserved
            // pointer. S_OK/S_FALSE require a matching CoUninitialize; RPC_E_CHANGED_MODE means
            // COM is already initialized on this thread in another apartment model.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(format!("CoInitializeEx failed: 0x{:08X}", hr.0 as u32))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: balances the successful CoInitializeEx call on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct MfGuard;

    impl MfGuard {
        fn init() -> Result<Self, String> {
            // SAFETY: initializes Media Foundation without Winsock; MFShutdown balances it on drop.
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }
                .map_err(|e| format!("MFStartup failed: {e}"))?;
            Ok(Self)
        }
    }

    impl Drop for MfGuard {
        fn drop(&mut self) {
            // SAFETY: balances the successful MFStartup call in MfGuard::init.
            let _ = unsafe { MFShutdown() };
        }
    }

    struct BufferLock<'a> {
        buffer: &'a IMFMediaBuffer,
    }

    impl<'a> BufferLock<'a> {
        fn lock(buffer: &'a IMFMediaBuffer) -> Result<(*const u8, usize, Self), String> {
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut cur_len: u32 = 0;
            // SAFETY: `buffer` is a valid IMFMediaBuffer and out pointers are initialized locals.
            unsafe { buffer.Lock(&mut ptr, None, Some(&mut cur_len)) }
                .map_err(|e| format!("IMFMediaBuffer::Lock failed: {e}"))?;
            Ok((ptr.cast_const(), cur_len as usize, Self { buffer }))
        }
    }

    impl Drop for BufferLock<'_> {
        fn drop(&mut self) {
            // SAFETY: balances the successful Lock call in BufferLock::lock.
            let _ = unsafe { self.buffer.Unlock() };
        }
    }

    struct Buffer2DLock<'a> {
        buffer: &'a IMF2DBuffer,
    }

    impl<'a> Buffer2DLock<'a> {
        fn lock(buffer: &'a IMF2DBuffer) -> Result<(*const u8, i32, Self), String> {
            let mut scanline0: *mut u8 = std::ptr::null_mut();
            let mut pitch: i32 = 0;
            // SAFETY: `buffer` is a valid IMF2DBuffer and out pointers are initialized locals.
            unsafe { buffer.Lock2D(&mut scanline0, &mut pitch) }
                .map_err(|e| format!("IMF2DBuffer::Lock2D failed: {e}"))?;
            Ok((scanline0.cast_const(), pitch, Self { buffer }))
        }
    }

    impl Drop for Buffer2DLock<'_> {
        fn drop(&mut self) {
            // SAFETY: balances the successful Lock2D call in Buffer2DLock::lock.
            let _ = unsafe { self.buffer.Unlock2D() };
        }
    }

    struct CoTaskMemGuard<T> {
        ptr: *mut T,
    }

    impl<T> Drop for CoTaskMemGuard<T> {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: `ptr` was allocated by CoTaskMemAlloc (via WASAPI GetMixFormat).
                unsafe { CoTaskMemFree(Some(self.ptr.cast())) };
            }
        }
    }

    fn read_video_format(
        reader: &IMFSourceReader,
    ) -> Result<(u32, u32, u32, u32, bool, i32), String> {
        // SAFETY: `reader` is a live IMFSourceReader with an active video stream.
        let mt: IMFMediaType = unsafe { reader.GetCurrentMediaType(VIDEO_STREAM) }
            .map_err(|e| format!("GetCurrentMediaType(video) failed: {e}"))?;

        // SAFETY: querying standard GUID and UINT64 attributes from the negotiated media type.
        let subtype = unsafe { mt.GetGUID(&MF_MT_SUBTYPE) }
            .map_err(|e| format!("MF_MT_SUBTYPE missing: {e}"))?;
        let is_nv12 = subtype == MFVideoFormat_NV12;
        if !is_nv12 && subtype != MFVideoFormat_RGB32 {
            return Err(format!("Unsupported negotiated video subtype: {subtype:?}"));
        }

        // SAFETY: MF_MT_FRAME_SIZE is a packed (width, height) UINT64 attribute.
        let (width, height) = unpack_u64(
            unsafe { mt.GetUINT64(&MF_MT_FRAME_SIZE) }
                .map_err(|e| format!("MF_MT_FRAME_SIZE missing: {e}"))?,
        );
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(format!(
                "Video dimensions {width}x{height} exceed safety limits"
            ));
        }

        // SAFETY: MF_MT_FRAME_RATE is optional; default to 0/0 when unavailable.
        let (fps_num, fps_den) = unsafe { mt.GetUINT64(&MF_MT_FRAME_RATE) }
            .map(unpack_u64)
            .unwrap_or((0, 0));

        // SAFETY: MF_MT_DEFAULT_STRIDE stores a signed 32-bit stride in a UINT32 attribute.
        let stride = match unsafe { mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
            Ok(raw) => raw as i32,
            Err(_) => {
                let fourcc = if is_nv12 {
                    MFVideoFormat_NV12.data1
                } else {
                    MFVideoFormat_RGB32.data1
                };
                // SAFETY: MFGetStrideForBitmapInfoHeader computes the default row pitch in bytes.
                unsafe { MFGetStrideForBitmapInfoHeader(fourcc, width) }.unwrap_or_else(|_| {
                    if is_nv12 {
                        width as i32
                    } else {
                        (width * 4) as i32
                    }
                })
            }
        };

        Ok((width, height, fps_num, fps_den, is_nv12, stride))
    }

    fn read_audio_format(reader: &IMFSourceReader) -> Result<(u32, u16), String> {
        // SAFETY: `reader` is a live IMFSourceReader with an active audio stream.
        let mt: IMFMediaType = unsafe { reader.GetCurrentMediaType(AUDIO_STREAM) }
            .map_err(|e| format!("GetCurrentMediaType(audio) failed: {e}"))?;
        // SAFETY: querying audio sample rate and channel count from the negotiated media type.
        let sample_rate = unsafe { mt.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }
            .map_err(|e| format!("MF_MT_AUDIO_SAMPLES_PER_SECOND missing: {e}"))?;
        // SAFETY: querying audio channel count from the negotiated media type.
        let channels_u32 = unsafe { mt.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }
            .map_err(|e| format!("MF_MT_AUDIO_NUM_CHANNELS missing: {e}"))?;
        let channels = u16::try_from(channels_u32)
            .map_err(|_| format!("Invalid audio channel count: {channels_u32}"))?;
        if sample_rate == 0 || channels == 0 {
            return Err(format!(
                "Invalid audio format: {sample_rate} Hz, {channels} ch"
            ));
        }
        Ok((sample_rate, channels))
    }

    fn probe_video_stream(reader: &IMFSourceReader) -> Option<(u32, u32, u32, u32, bool, i32)> {
        // SAFETY: selecting the first video stream on a live reader.
        unsafe { reader.SetStreamSelection(VIDEO_STREAM, true) }.ok()?;

        let candidates = [MFVideoFormat_RGB32, MFVideoFormat_NV12];
        let mut selected = false;
        for subtype in candidates {
            // SAFETY: creating a partial media type requesting decoded RGB32 or NV12 output.
            let Ok(mt) = (unsafe { MFCreateMediaType() }) else {
                continue;
            };
            // SAFETY: setting major type on the newly created IMFMediaType.
            let major_ok = unsafe { mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video) }.is_ok();
            // SAFETY: setting subtype on the newly created IMFMediaType.
            let sub_ok = unsafe { mt.SetGUID(&MF_MT_SUBTYPE, &subtype) }.is_ok();
            if !major_ok || !sub_ok {
                continue;
            }
            // SAFETY: configuring the first video stream output format on `reader`.
            if unsafe { reader.SetCurrentMediaType(VIDEO_STREAM, None, &mt) }.is_ok() {
                selected = true;
                break;
            }
        }
        if !selected {
            // SAFETY: deselecting an unsupported video stream avoids wasting work during reads.
            let _ = unsafe { reader.SetStreamSelection(VIDEO_STREAM, false) };
            return None;
        }

        match read_video_format(reader) {
            Ok(fmt) => Some(fmt),
            Err(_) => {
                // SAFETY: deselecting an unusable video stream.
                let _ = unsafe { reader.SetStreamSelection(VIDEO_STREAM, false) };
                None
            }
        }
    }

    fn probe_audio_stream(reader: &IMFSourceReader) -> Option<(u32, u16)> {
        // SAFETY: selecting the first audio stream; missing stream is non-fatal.
        if unsafe { reader.SetStreamSelection(AUDIO_STREAM, true) }.is_err() {
            return None;
        }
        // SAFETY: creating a partial media type requesting 32-bit float PCM output.
        let Ok(mt) = (unsafe { MFCreateMediaType() }) else {
            // SAFETY: deselecting audio stream on failure.
            let _ = unsafe { reader.SetStreamSelection(AUDIO_STREAM, false) };
            return None;
        };
        // SAFETY: setting major type on the newly created IMFMediaType.
        let major_ok = unsafe { mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio) }.is_ok();
        // SAFETY: setting float PCM subtype on the newly created IMFMediaType.
        let sub_ok = unsafe { mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float) }.is_ok();
        // SAFETY: configuring the first audio stream output format on `reader`.
        let configured = major_ok
            && sub_ok
            && unsafe { reader.SetCurrentMediaType(AUDIO_STREAM, None, &mt) }.is_ok();
        if !configured {
            // SAFETY: deselecting an unsupported audio stream so video-only files keep playing.
            let _ = unsafe { reader.SetStreamSelection(AUDIO_STREAM, false) };
            return None;
        }
        match read_audio_format(reader) {
            Ok(fmt) => Some(fmt),
            Err(_) => {
                // SAFETY: deselecting an unusable audio stream.
                let _ = unsafe { reader.SetStreamSelection(AUDIO_STREAM, false) };
                None
            }
        }
    }

    fn read_duration_100ns(reader: &IMFSourceReader) -> i64 {
        // SAFETY: querying the standard MF_PD_DURATION attribute on the media source.
        let Ok(pv) = (unsafe { reader.GetPresentationAttribute(MEDIA_SOURCE, &MF_PD_DURATION) })
        else {
            return 0;
        };
        i64::try_from(&pv)
            .or_else(|_| u64::try_from(&pv).map(|v| v.min(i64::MAX as u64) as i64))
            .unwrap_or(0)
            .max(0)
    }

    fn decode_video_buffer_into(
        buffer: &IMFMediaBuffer,
        width: u32,
        height: u32,
        is_nv12: bool,
        fallback_stride: i32,
        out: &mut Vec<u32>,
    ) -> Result<(), String> {
        let h = height as usize;
        let w = width as usize;

        if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
            // SAFETY: querying whether the 2D buffer has contiguous scanline layout.
            let contiguous = unsafe { buf2d.IsContiguousFormat() }
                .ok()
                .is_some_and(|b| b.as_bool());
            if contiguous {
                let (scanline0, pitch, _lock) = Buffer2DLock::lock(&buf2d)?;
                if !scanline0.is_null() && pitch != 0 {
                    let abs_pitch = pitch.unsigned_abs() as usize;
                    let min_required = if is_nv12 {
                        let uv_rows = h.div_ceil(2);
                        abs_pitch.checked_mul(h + uv_rows)
                    } else {
                        (h - 1)
                            .checked_mul(abs_pitch)
                            .and_then(|n| n.checked_add(w * 4))
                    };
                    // SAFETY: querying the contiguous byte length of the locked 2D buffer.
                    let avail = unsafe { buf2d.GetContiguousLength() }.unwrap_or(0) as usize;
                    if let Some(req) = min_required
                        && avail >= req
                    {
                        if is_nv12 && pitch > 0 {
                            // SAFETY: `scanline0` is locked and `avail >= req` covers Y and UV planes.
                            let slice = unsafe { std::slice::from_raw_parts(scanline0, req) };
                            if nv12_to_bgra_into(slice, width, height, abs_pitch, out) {
                                return Ok(());
                            }
                            return Err("Failed to convert NV12 2D video frame".to_string());
                        } else if !is_nv12 && pitch > 0 {
                            // SAFETY: `scanline0` is locked and `avail >= req` covers all `h` rows.
                            let slice = unsafe { std::slice::from_raw_parts(scanline0, req) };
                            if rgb32_to_bgra_into(slice, width, height, abs_pitch as isize, out) {
                                return Ok(());
                            }
                            return Err("Failed to convert RGB32 2D video frame".to_string());
                        } else if !is_nv12 && pitch < 0 {
                            // SAFETY: `buf2d` is contiguous and locked, covering `h` rows spaced by
                            // `abs_pitch` ending at `scanline0` (row 0).
                            let base = unsafe { scanline0.sub((h - 1) * abs_pitch) };
                            // SAFETY: `base` points to the start of the contiguous `req`-byte frame.
                            let slice = unsafe { std::slice::from_raw_parts(base, req) };
                            if rgb32_to_bgra_into(slice, width, height, -(abs_pitch as isize), out)
                            {
                                return Ok(());
                            }
                            return Err(
                                "Failed to convert bottom-up RGB32 2D video frame".to_string()
                            );
                        }
                    }
                }
            }
        }

        let (ptr, cur_len, _lock) = BufferLock::lock(buffer)?;
        if ptr.is_null() || cur_len == 0 {
            return Err("Decoded video buffer is empty".to_string());
        }
        // SAFETY: `ptr` is locked for the lifetime of `_lock` and valid for `cur_len` bytes.
        let slice = unsafe { std::slice::from_raw_parts(ptr, cur_len) };
        let ok = if is_nv12 {
            let stride = if fallback_stride > 0 {
                fallback_stride as usize
            } else {
                w
            };
            nv12_to_bgra_into(slice, width, height, stride, out)
        } else {
            let stride = if fallback_stride != 0 {
                fallback_stride as isize
            } else {
                (w * 4) as isize
            };
            rgb32_to_bgra_into(slice, width, height, stride, out)
        };
        if ok {
            Ok(())
        } else {
            Err("Failed to convert decoded video frame".to_string())
        }
    }

    /// Windows Media Foundation decoder backed by `IMFSourceReader`.
    pub struct MfDecoder {
        // Drop order matters: release reader before MFShutdown, and MFShutdown before CoUninitialize.
        reader: IMFSourceReader,
        info: MediaInfo,
        video_is_nv12: bool,
        video_stride: i32,
        _mf: MfGuard,
        _com: ComGuard,
    }

    impl MfDecoder {
        /// Open a media file for sequential video and audio decoding.
        pub fn open(path: &Path) -> Result<Self, String> {
            let com = ComGuard::init()?;
            let mf = MfGuard::init()?;

            let mut attrs: Option<IMFAttributes> = None;
            // SAFETY: creating an attribute store with capacity 1 to configure the source reader.
            unsafe { MFCreateAttributes(&mut attrs, 1) }
                .map_err(|e| format!("MFCreateAttributes failed: {e}"))?;
            let attrs = attrs.ok_or_else(|| "MFCreateAttributes returned null".to_string())?;
            // SAFETY: enabling video processing lets Media Foundation convert YUV to RGB32.
            unsafe { attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1) }
                .map_err(|e| format!("SetUINT32(ENABLE_VIDEO_PROCESSING) failed: {e}"))?;

            let wide = path_to_wide(path);
            // SAFETY: `wide` is NUL-terminated UTF-16 and `attrs` is a valid IMFAttributes store.
            let reader = unsafe { MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs) }
                .map_err(|e| format!("MFCreateSourceReaderFromURL failed: {e}"))?;

            let video = probe_video_stream(&reader);
            let audio = probe_audio_stream(&reader);
            if video.is_none() && audio.is_none() {
                return Err("No supported video or audio streams found".to_string());
            }

            let duration_100ns = read_duration_100ns(&reader);
            let (width, height, fps_num, fps_den, video_is_nv12, video_stride) =
                video.unwrap_or((0, 0, 0, 0, false, 0));
            let (audio_sample_rate, audio_channels) = audio.unwrap_or((0, 0));

            let info = MediaInfo {
                width,
                height,
                fps_num,
                fps_den,
                duration_100ns,
                has_video: video.is_some(),
                has_audio: audio.is_some(),
                audio_sample_rate,
                audio_channels,
                format_label: format_label_from_path(path),
            };

            Ok(Self {
                reader,
                info,
                video_is_nv12,
                video_stride,
                _mf: mf,
                _com: com,
            })
        }

        /// Metadata describing the opened media streams.
        pub fn info(&self) -> &MediaInfo {
            &self.info
        }

        /// Decode the next video frame directly into the caller's reusable `buf`, avoiding
        /// per-frame heap allocations during playback. Returns `(width, height, pts_100ns, dur)`.
        pub fn read_next_video_into(
            &mut self,
            buf: &mut Vec<u32>,
        ) -> Result<Option<(u32, u32, i64, i64)>, String> {
            if !self.info.has_video {
                return Ok(None);
            }

            for _ in 0..MAX_EMPTY_TICKS {
                let mut flags: u32 = 0;
                let mut timestamp: i64 = 0;
                let mut sample = None;
                // SAFETY: `self.reader` is live and all out pointers reference initialized locals.
                unsafe {
                    self.reader.ReadSample(
                        VIDEO_STREAM,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                }
                .map_err(|e| format!("ReadSample(video) failed: {e}"))?;

                if flags & FLAG_EOS != 0 {
                    return Ok(None);
                }
                if flags & FLAG_TYPE_CHANGED != 0 {
                    let (w, h, fn_, fd, is_nv12, stride) = read_video_format(&self.reader)?;
                    self.info.width = w;
                    self.info.height = h;
                    self.info.fps_num = fn_;
                    self.info.fps_den = fd;
                    self.video_is_nv12 = is_nv12;
                    self.video_stride = stride;
                }
                if flags & FLAG_STREAM_TICK != 0 {
                    continue;
                }

                if let Some(sample) = sample {
                    // SAFETY: querying presentation time and duration from the decoded sample.
                    let pts_100ns = unsafe { sample.GetSampleTime() }.unwrap_or(timestamp);
                    // SAFETY: querying optional sample duration.
                    let duration_100ns = unsafe { sample.GetSampleDuration() }.unwrap_or(0);
                    // SAFETY: consolidating sample buffers into one contiguous IMFMediaBuffer.
                    let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                        .map_err(|e| format!("ConvertToContiguousBuffer(video) failed: {e}"))?;

                    decode_video_buffer_into(
                        &buffer,
                        self.info.width,
                        self.info.height,
                        self.video_is_nv12,
                        self.video_stride,
                        buf,
                    )?;
                    if buf.is_empty() {
                        return Err("Failed to convert decoded video frame".to_string());
                    }

                    return Ok(Some((
                        self.info.width,
                        self.info.height,
                        pts_100ns,
                        duration_100ns,
                    )));
                }
            }

            Err("Video decoder exceeded maximum consecutive empty ticks".to_string())
        }

        /// Decode and return the next video frame, or `Ok(None)` at end of stream.
        pub fn read_next_video(&mut self) -> Result<Option<VideoFrame>, String> {
            let mut bgra = Vec::new();
            let Some((width, height, pts_100ns, duration_100ns)) =
                self.read_next_video_into(&mut bgra)?
            else {
                return Ok(None);
            };
            Ok(Some(VideoFrame {
                image: DecodedImage {
                    width,
                    height,
                    bgra,
                    opaque: true,
                    format_label: self.info.format_label.clone(),
                },
                pts_100ns,
                duration_100ns,
            }))
        }

        /// Decode and return the next audio PCM float chunk, or `Ok(None)` at end of stream.
        pub fn read_next_audio(&mut self) -> Result<Option<AudioChunk>, String> {
            if !self.info.has_audio {
                return Ok(None);
            }

            for _ in 0..MAX_EMPTY_TICKS {
                let mut flags: u32 = 0;
                let mut timestamp: i64 = 0;
                let mut sample = None;
                // SAFETY: `self.reader` is live and all out pointers reference initialized locals.
                unsafe {
                    self.reader.ReadSample(
                        AUDIO_STREAM,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                }
                .map_err(|e| format!("ReadSample(audio) failed: {e}"))?;

                if flags & FLAG_EOS != 0 {
                    return Ok(None);
                }
                if flags & FLAG_TYPE_CHANGED != 0 {
                    let (rate, ch) = read_audio_format(&self.reader)?;
                    self.info.audio_sample_rate = rate;
                    self.info.audio_channels = ch;
                }
                if flags & FLAG_STREAM_TICK != 0 {
                    continue;
                }

                if let Some(sample) = sample {
                    // SAFETY: querying presentation time from the decoded audio sample.
                    let pts_100ns = unsafe { sample.GetSampleTime() }.unwrap_or(timestamp);
                    // SAFETY: consolidating audio buffers into one contiguous IMFMediaBuffer.
                    let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                        .map_err(|e| format!("ConvertToContiguousBuffer(audio) failed: {e}"))?;
                    let (ptr, cur_len, _lock) = BufferLock::lock(&buffer)?;
                    let samples = if ptr.is_null() || cur_len < 4 {
                        Vec::new()
                    } else {
                        // SAFETY: `ptr` is locked for the lifetime of `_lock` and valid for `cur_len` bytes.
                        let bytes = unsafe { std::slice::from_raw_parts(ptr, cur_len) };
                        bytes
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .collect()
                    };
                    return Ok(Some(AudioChunk {
                        samples,
                        pts_100ns,
                        sample_rate: self.info.audio_sample_rate,
                        channels: self.info.audio_channels,
                    }));
                }
            }

            Err("Audio decoder exceeded maximum consecutive empty ticks".to_string())
        }

        /// Seek all selected streams to `pos_100ns` (clamped to `>= 0`) and flush pending samples.
        pub fn seek_100ns(&mut self, pos_100ns: i64) -> Result<(), String> {
            let guid_null = GUID::zeroed();
            let position = PROPVARIANT::from(pos_100ns.max(0));
            // SAFETY: `guid_null` requests 100-nanosecond units and `position` is a VT_I8 PROPVARIANT.
            unsafe { self.reader.SetCurrentPosition(&guid_null, &position) }
                .map_err(|e| format!("SetCurrentPosition failed: {e}"))?;
            // SAFETY: flushing clears any stale buffered samples after seeking.
            let _ = unsafe { self.reader.Flush(ALL_STREAMS) };
            Ok(())
        }
    }

    /// Shared-mode WASAPI audio renderer accepting interleaved 32-bit float PCM.
    pub struct WasapiOutput {
        // Drop order matters: stop and release audio interfaces before CoUninitialize.
        render_client: IAudioRenderClient,
        audio_client: IAudioClient,
        buffer_frames: u32,
        channels: u16,
        sample_rate: u32,
        started: bool,
        scratch: Vec<f32>,
        _com: ComGuard,
    }

    impl WasapiOutput {
        /// Open the default console render endpoint for interleaved 32-bit float PCM playback.
        pub fn open(sample_rate: u32, channels: u16) -> Result<Self, String> {
            if sample_rate == 0 || channels == 0 {
                return Err(format!(
                    "Invalid audio output format: {sample_rate} Hz, {channels} ch"
                ));
            }

            let com = ComGuard::init()?;
            // SAFETY: instantiating the system MMDeviceEnumerator COM class.
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                    .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator) failed: {e}"))?;
            // SAFETY: retrieving the default console render endpoint.
            let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
                .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
            // SAFETY: activating IAudioClient on the render endpoint.
            let audio_client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
                .map_err(|e| format!("IMMDevice::Activate(IAudioClient) failed: {e}"))?;

            // SAFETY: retrieving the endpoint mix format; freed by CoTaskMemGuard on drop.
            let mix_ptr = unsafe { audio_client.GetMixFormat() }
                .map_err(|e| format!("IAudioClient::GetMixFormat failed: {e}"))?;
            let _mix_guard = CoTaskMemGuard { ptr: mix_ptr };

            let block_align = channels
                .checked_mul(4)
                .ok_or_else(|| "Audio block alignment overflow".to_string())?;
            let avg_bytes = sample_rate
                .checked_mul(u32::from(block_align))
                .ok_or_else(|| "Audio byte rate overflow".to_string())?;

            let stream_flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

            let init_res = if channels <= 2 {
                let wf = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                    nChannels: channels,
                    nSamplesPerSec: sample_rate,
                    nAvgBytesPerSec: avg_bytes,
                    nBlockAlign: block_align,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                // SAFETY: `wf` is a valid IEEE float WAVEFORMATEX alive for the Initialize call.
                unsafe {
                    audio_client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        stream_flags,
                        WASAPI_BUFFER_100NS,
                        0,
                        &wf,
                        None,
                    )
                }
            } else {
                let wfx = WAVEFORMATEXTENSIBLE {
                    Format: WAVEFORMATEX {
                        wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                        nChannels: channels,
                        nSamplesPerSec: sample_rate,
                        nAvgBytesPerSec: avg_bytes,
                        nBlockAlign: block_align,
                        wBitsPerSample: 32,
                        cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>()
                            - std::mem::size_of::<WAVEFORMATEX>())
                            as u16,
                    },
                    Samples: WAVEFORMATEXTENSIBLE_0 {
                        wValidBitsPerSample: 32,
                    },
                    dwChannelMask: default_channel_mask(channels),
                    SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
                };
                // SAFETY: `wfx` starts with `WAVEFORMATEX` and `cbSize` covers the extended fields.
                unsafe {
                    audio_client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        stream_flags,
                        WASAPI_BUFFER_100NS,
                        0,
                        std::ptr::addr_of!(wfx.Format),
                        None,
                    )
                }
            };

            let (actual_rate, actual_channels) = if init_res.is_ok() {
                (sample_rate, channels)
            } else {
                // SAFETY: fallback to the device's native mix format if auto-conversion rejected the source format.
                let mix = unsafe { std::ptr::read_unaligned(mix_ptr) };
                if mix.wBitsPerSample != 32 || mix.nChannels == 0 || mix.nSamplesPerSec == 0 {
                    return Err(format!(
                        "IAudioClient::Initialize failed: {}",
                        init_res.err().map(|e| e.to_string()).unwrap_or_default()
                    ));
                }
                // SAFETY: `mix_ptr` is owned by `_mix_guard` and remains valid for Initialize.
                unsafe {
                    audio_client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        0,
                        WASAPI_BUFFER_100NS,
                        0,
                        mix_ptr,
                        None,
                    )
                }
                .map_err(|e| {
                    format!("IAudioClient::Initialize (mix format fallback) failed: {e}")
                })?;
                (mix.nSamplesPerSec, mix.nChannels)
            };

            // SAFETY: `audio_client` has been initialized.
            let buffer_frames = unsafe { audio_client.GetBufferSize() }
                .map_err(|e| format!("IAudioClient::GetBufferSize failed: {e}"))?;
            // SAFETY: retrieving IAudioRenderClient from the initialized audio client.
            let render_client: IAudioRenderClient = unsafe { audio_client.GetService() }
                .map_err(|e| format!("IAudioClient::GetService(IAudioRenderClient) failed: {e}"))?;

            Ok(Self {
                render_client,
                audio_client,
                buffer_frames,
                channels: actual_channels,
                sample_rate: actual_rate,
                started: false,
                scratch: Vec::new(),
                _com: com,
            })
        }

        /// Actual sample rate accepted by WASAPI.
        pub fn sample_rate(&self) -> u32 {
            self.sample_rate
        }

        /// Actual channel count accepted by WASAPI.
        pub fn channels(&self) -> u16 {
            self.channels
        }

        /// Write as many frames from `interleaved_f32` as currently fit in the WASAPI buffer.
        /// Returns the number of `f32` samples consumed.
        pub fn write_samples(
            &mut self,
            interleaved_f32: &[f32],
            volume: f32,
            muted: bool,
        ) -> Result<usize, String> {
            let ch = usize::from(self.channels);
            if ch == 0 || interleaved_f32.is_empty() {
                return Ok(0);
            }
            let input_frames = interleaved_f32.len() / ch;
            if input_frames == 0 {
                return Ok(0);
            }

            // SAFETY: `self.audio_client` is initialized.
            let padding = unsafe { self.audio_client.GetCurrentPadding() }
                .map_err(|e| format!("IAudioClient::GetCurrentPadding failed: {e}"))?;
            let free_frames = self.buffer_frames.saturating_sub(padding);
            let frames_to_write = free_frames.min(input_frames as u32);
            if frames_to_write == 0 {
                return Ok(0);
            }

            let samples_to_write = frames_to_write as usize * ch;
            let bytes_to_write = samples_to_write * std::mem::size_of::<f32>();

            self.scratch.resize(samples_to_write, 0.0);
            scale_pcm_f32(
                &interleaved_f32[..samples_to_write],
                &mut self.scratch[..samples_to_write],
                volume,
                muted,
            );

            // SAFETY: requesting `frames_to_write <= free_frames` from the render buffer.
            let dst_ptr = unsafe { self.render_client.GetBuffer(frames_to_write) }
                .map_err(|e| format!("IAudioRenderClient::GetBuffer failed: {e}"))?;

            // SAFETY: `dst_ptr` is valid for `bytes_to_write` bytes until ReleaseBuffer is called.
            // Using copy_nonoverlapping avoids assuming `f32` alignment on `dst_ptr`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.scratch.as_ptr().cast::<u8>(),
                    dst_ptr,
                    bytes_to_write,
                );
            }

            let release_flags = if muted {
                AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
            } else {
                0
            };
            // SAFETY: releases the exact `frames_to_write` obtained from GetBuffer above.
            unsafe {
                self.render_client
                    .ReleaseBuffer(frames_to_write, release_flags)
            }
            .map_err(|e| format!("IAudioRenderClient::ReleaseBuffer failed: {e}"))?;

            Ok(samples_to_write)
        }

        /// Start audio playback on the endpoint.
        pub fn start(&mut self) -> Result<(), String> {
            if !self.started {
                // SAFETY: `self.audio_client` is initialized.
                unsafe { self.audio_client.Start() }
                    .map_err(|e| format!("IAudioClient::Start failed: {e}"))?;
                self.started = true;
            }
            Ok(())
        }

        /// Stop audio playback on the endpoint.
        pub fn stop(&mut self) {
            if self.started {
                // SAFETY: `self.audio_client` is initialized.
                let _ = unsafe { self.audio_client.Stop() };
                self.started = false;
            }
        }

        /// Stop playback and flush all buffered audio frames (used on seek or pause).
        pub fn reset(&mut self) -> Result<(), String> {
            self.stop();
            // SAFETY: `self.audio_client` is stopped and initialized.
            unsafe { self.audio_client.Reset() }
                .map_err(|e| format!("IAudioClient::Reset failed: {e}"))
        }
    }

    impl Drop for WasapiOutput {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(windows)]
pub use win::{MfDecoder, WasapiOutput};

// ---------------------------------------------------------------------------------------------
// Host unit tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn channel_diff(a: u32, b: u32) -> u8 {
        let dr = ((a >> 16) & 0xff).abs_diff((b >> 16) & 0xff);
        let dg = ((a >> 8) & 0xff).abs_diff((b >> 8) & 0xff);
        let db = (a & 0xff).abs_diff(b & 0xff);
        dr.max(dg).max(db) as u8
    }

    #[test]
    fn nv12_to_bgra_bt709_primaries_and_padding_stride() {
        // 4x2 frame with stride 6 (2 bytes of padding per row).
        // Top-left 2x2: black (Y=16, U=128, V=128)
        // Top-right 2x2: white (Y=235, U=128, V=128)
        let width = 4u32;
        let height = 2u32;
        let stride = 6usize;
        let nv12 = vec![
            // Y plane (2 rows * 6 bytes)
            16, 16, 235, 235, 99, 99, // row 0 + padding
            16, 16, 235, 235, 77, 77, // row 1 + padding
            // UV plane (1 row * 6 bytes)
            128, 128, 128, 128, 55, 55,
        ];
        let bgra = nv12_to_bgra(&nv12, width, height, stride);
        assert_eq!(bgra.len(), 8);
        for y in 0..2 {
            assert_eq!(bgra[y * 4], 0xFF00_0000);
            assert_eq!(bgra[y * 4 + 1], 0xFF00_0000);
            assert_eq!(bgra[y * 4 + 2], 0xFFFF_FFFF);
            assert_eq!(bgra[y * 4 + 3], 0xFFFF_FFFF);
        }

        // Test BT.709 limited-range red, green, and blue 2x2 blocks.
        let cases = [
            // (Y, U, V, expected 0xFFRRGGBB)
            (63u8, 102u8, 240u8, 0xFFFF_0000u32), // Red
            (173, 42, 26, 0xFF00_FF00),           // Green
            (32, 240, 118, 0xFF00_00FF),          // Blue
        ];
        for (y_val, u_val, v_val, expected) in cases {
            let buf = [
                y_val, y_val, 0xAA, 0xAA, // row 0 + padding (stride 4 for width 2)
                y_val, y_val, 0xBB, 0xBB, // row 1 + padding
                u_val, v_val, 0xCC, 0xCC, // UV row + padding
            ];
            let out = nv12_to_bgra(&buf, 2, 2, 4);
            assert_eq!(out.len(), 4);
            for px in out {
                assert_eq!(px >> 24, 0xFF);
                assert!(
                    channel_diff(px, expected) <= 2,
                    "got {px:#010X}, expected ~{expected:#010X}"
                );
            }
        }
    }

    #[test]
    fn nv12_to_bgra_rejects_invalid_inputs() {
        assert!(nv12_to_bgra(&[0; 16], 0, 2, 4).is_empty());
        assert!(nv12_to_bgra(&[0; 16], 2, 0, 4).is_empty());
        assert!(nv12_to_bgra(&[0; 16], 4, 2, 2).is_empty()); // stride < width
        assert!(nv12_to_bgra(&[0; 3], 4, 2, 4).is_empty()); // too short
    }

    #[test]
    fn rgb32_to_bgra_top_down_and_bottom_up() {
        // 2x2 image, stride 12 (8 pixel bytes + 4 padding bytes).
        // Row 0: red (B=0, G=0, R=255, A=0x11), green (B=0, G=255, R=0, A=0x22)
        // Row 1: blue (B=255, G=0, R=0, A=0x33), gray (B=10, G=20, R=30, A=0x00)
        let top_down = vec![
            0, 0, 255, 0x11, 0, 255, 0, 0x22, 0xEE, 0xEE, 0xEE, 0xEE, // row 0
            255, 0, 0, 0x33, 10, 20, 30, 0x00, 0xDD, 0xDD, 0xDD, 0xDD, // row 1
        ];
        let out_td = rgb32_to_bgra(&top_down, 2, 2, 12);
        assert_eq!(
            out_td,
            vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFF1E_140A]
        );

        // Negative stride: row 1 comes first in memory, then row 0.
        let bottom_up = vec![
            255, 0, 0, 0x33, 10, 20, 30, 0x00, 0xDD, 0xDD, 0xDD, 0xDD, // row 1
            0, 0, 255, 0x11, 0, 255, 0, 0x22, 0xEE, 0xEE, 0xEE, 0xEE, // row 0
        ];
        let out_bu = rgb32_to_bgra(&bottom_up, 2, 2, -12);
        assert_eq!(out_bu, out_td);

        assert!(rgb32_to_bgra(&top_down, 2, 2, 0).is_empty());
        assert!(rgb32_to_bgra(&top_down, 2, 2, 4).is_empty()); // stride too small
        assert!(rgb32_to_bgra(&top_down[..8], 2, 2, 8).is_empty()); // buffer too short
    }

    #[test]
    fn scale_pcm_f32_volume_mute_and_clamp() {
        let src = [-1.0f32, -0.5, 0.0, 0.5, 1.0];
        let mut dst = [9.0f32; 5];

        scale_pcm_f32(&src, &mut dst, 0.5, false);
        assert_eq!(dst, [-0.5, -0.25, 0.0, 0.25, 0.5]);

        scale_pcm_f32(&src, &mut dst, 1.0, true);
        assert_eq!(dst, [0.0; 5]);

        scale_pcm_f32(&src, &mut dst, 2.5, false);
        assert_eq!(dst, src);

        scale_pcm_f32(&src, &mut dst, -0.3, false);
        assert_eq!(dst, [0.0; 5]);

        scale_pcm_f32(&src, &mut dst, f32::NAN, false);
        assert_eq!(dst, [0.0; 5]);
    }

    #[test]
    fn playable_extensions_and_time_formatting() {
        for ext in [
            "mp4", ".MP4", "m4v", "mkv", "mov", "avi", "wmv", "webm", "mpg", "mpeg", "ts", "m2ts",
            "3gp", "3g2", "asf", "flv",
        ] {
            assert!(is_playable_video_ext(ext), "expected playable: {ext}");
        }
        for ext in ["png", "jpg", "txt", "rs", "mp3", "wav", ""] {
            assert!(!is_playable_video_ext(ext), "expected non-playable: {ext}");
        }

        assert_eq!(format_time_100ns(-50_000_000), "0:00");
        assert_eq!(format_time_100ns(0), "0:00");
        assert_eq!(format_time_100ns(83 * 10_000_000), "1:23");
        assert_eq!(format_time_100ns(3725 * 10_000_000), "1:02:05");
        assert_eq!(format_time_100ns(839_999_999), "1:23");

        assert_eq!(format_time_hms_100ns(-50_000_000), "00:00:00");
        assert_eq!(format_time_hms_100ns(0), "00:00:00");
        assert_eq!(format_time_hms_100ns(5 * 10_000_000), "00:00:05");
        assert_eq!(format_time_hms_100ns(83 * 10_000_000), "00:01:23");
        assert_eq!(format_time_hms_100ns(3725 * 10_000_000), "01:02:05");
    }

    #[test]
    fn frame_into_helpers_reuse_buffer_allocation() {
        let mut buf = Vec::with_capacity(16);
        let ptr_before = buf.as_ptr();
        let src = [
            0u8, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 10, 20, 30, 255,
        ];
        assert!(rgb32_to_bgra_into(&src, 2, 2, 8, &mut buf));
        assert_eq!(buf.as_ptr(), ptr_before);
        assert_eq!(buf.len(), 4);
        assert_eq!(buf[0], 0xFFFF_0000);

        let nv12 = [16u8, 235, 16, 235, 128, 128];
        assert!(nv12_to_bgra_into(&nv12, 2, 2, 2, &mut buf));
        assert_eq!(buf.as_ptr(), ptr_before);
        assert_eq!(buf.len(), 4);
        assert_eq!(buf[0], 0xFF00_0000);
        assert_eq!(buf[1], 0xFFFF_FFFF);
    }

    #[test]
    fn media_info_helpers() {
        let info = MediaInfo {
            fps_num: 30_000,
            fps_den: 1001,
            duration_100ns: 125_000_000,
            ..Default::default()
        };
        assert!((info.fps() - 29.970_029_97).abs() < 1e-6);
        assert!((info.duration_secs() - 12.5).abs() < 1e-9);

        let empty = MediaInfo::default();
        assert_eq!(empty.fps(), 0.0);
        assert_eq!(empty.duration_secs(), 0.0);
    }

    #[test]
    fn no_em_dash_in_media_player() {
        let src = include_str!("media_player.rs");
        assert!(
            !src.contains('\u{2014}'),
            "em-dash found in media_player.rs"
        );
    }
}
