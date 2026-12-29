//! Test media for the thumbnail scenario, made with what Windows ships: pictures with the Windows
//! Imaging Component, short videos with Media Foundation's H.264 encoder.

use crate::logic;
use windows::{
    Win32::{
        Foundation::GENERIC_WRITE,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
            GUID_WICPixelFormat24bppBGR, IWICImagingFactory, WICBitmapEncoderNoCache,
        },
        Media::MediaFoundation::{
            IMFMediaType, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
            MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
            MF_VERSION, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
            MFCreateSinkWriterFromURL, MFMediaType_Video, MFSTARTUP_FULL, MFShutdown, MFStartup,
            MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        },
    },
    core::{GUID, PCWSTR},
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const PICTURE: (usize, usize) = (1600, 1200);
const VIDEO: (usize, usize) = (640, 480);
const VIDEO_FRAMES: i64 = 60;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn write_picture(factory: &IWICImagingFactory, path: &str, container: &GUID, seed: u64) -> R<()> {
    let (w, h) = PICTURE;
    let pixels = logic::picture(seed, w, h);
    let name = wide(path);
    // SAFETY: COM calls on interfaces owned here; the path is NUL terminated, the pixel buffer is
    // exactly `h` rows of `w * 3` bytes, and every out pointer is a local.
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR(name.as_ptr()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(container, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or("no encoder frame")?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(w as u32, h as u32)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat24bppBGR {
            return Err("the encoder wants another pixel format".into());
        }
        frame.WritePixels(h as u32, (w * 3) as u32, &pixels)?;
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(())
}

/// A video media type of the test size and frame rate with the given pixel format.
fn video_type(subtype: &GUID) -> R<IMFMediaType> {
    let (w, h) = (VIDEO.0 as u64, VIDEO.1 as u64);
    // SAFETY: sets attributes on a media type created here.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (w << 32) | h)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (30 << 32) | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        Ok(t)
    }
}

fn write_video(path: &str, seed: u64) -> R<()> {
    let (w, h) = VIDEO;
    // RGB32 frames of one picture; the shell takes a frame from inside the clip.
    let bgr = logic::picture(seed, w, h);
    let mut bgra = vec![0u8; w * h * 4];
    for (to, from) in bgra
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bgr.as_chunks::<3>().0)
    {
        to[..3].copy_from_slice(from);
        to[3] = 255;
    }
    let name = wide(path);
    // SAFETY: Media Foundation calls on objects owned here; the buffer is locked, filled with
    // exactly its length and unlocked before it is used.
    unsafe {
        let writer = MFCreateSinkWriterFromURL(PCWSTR(name.as_ptr()), None, None)?;
        let out = video_type(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 2_000_000)?;
        let stream = writer.AddStream(&out)?;
        let input = video_type(&MFVideoFormat_RGB32)?;
        writer.SetInputMediaType(stream, &input, None)?;
        writer.BeginWriting()?;
        let duration = 10_000_000 / 30;
        for i in 0..VIDEO_FRAMES {
            let buffer = MFCreateMemoryBuffer(bgra.len() as u32)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), data, bgra.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bgra.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(i * duration)?;
            sample.SetSampleDuration(duration)?;
            writer.WriteSample(stream, &sample)?;
        }
        writer.Finalize()?;
    }
    Ok(())
}

/// Create `images` pictures (half JPEG, half PNG) and `videos` MP4 clips in the new folder `dir`.
pub fn make(dir: &str, images: usize, videos: usize) -> R<()> {
    std::fs::create_dir_all(dir)?;
    let started = std::time::Instant::now();
    // SAFETY: initialises COM and Media Foundation for this thread; both live until the process
    // ends or MFShutdown below.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    // SAFETY: creates the imaging factory on the initialised apartment.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }?;
    for i in 0..images {
        let (ext, container) = if i % 2 == 0 {
            ("jpg", &GUID_ContainerFormatJpeg)
        } else {
            ("png", &GUID_ContainerFormatPng)
        };
        write_picture(
            &factory,
            &format!("{dir}\\picture-{i:04}.{ext}"),
            container,
            i as u64 + 1,
        )?;
    }
    // "clip" sorts before "picture", so the videos are on the first screen of a name-sorted view.
    for i in 0..videos {
        write_video(&format!("{dir}\\clip-{i:02}.mp4"), 10_000 + i as u64)?;
    }
    // SAFETY: ends what MFStartup started.
    unsafe {
        MFShutdown()?;
    }
    println!(
        "created {images} pictures and {videos} videos in {dir} in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
