//! Streaming encoders. Each sample carries its actual elapsed time so slow
//! captures drop frames without speeding up playback.
use super::Profile;
use anyhow::{ensure, Context, Result};
use std::{
    borrow::Cow,
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    time::Duration,
};
use windows::{core::HSTRING, Win32::Media::MediaFoundation::*};

pub struct Mp4 {
    writer: IMFSinkWriter,
    stream: u32,
    bytes: usize,
}
impl Mp4 {
    pub fn new(path: &Path, p: Profile) -> Result<Self> {
        unsafe {
            let media = |subtype| -> Result<IMFMediaType> {
                let ty = MFCreateMediaType()?;
                ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                ty.SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(p.w) << 32) | u64::from(p.h))?;
                ty.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(p.fps) << 32) | 1)?;
                ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1_u64 << 32) | 1)?;
                Ok(ty)
            };
            let out = media(&MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, p.bitrate)?;
            let raw = media(&MFVideoFormat_RGB32)?;
            raw.SetUINT32(&MF_MT_DEFAULT_STRIDE, p.w * 4)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.context("无法配置编码器")?;
            attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
            // Avoid a large software lookahead queue under the manager's working-set cap.
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let writer =
                MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attributes)?;
            let stream = writer.AddStream(&out)?;
            writer.SetInputMediaType(stream, &raw, None)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                stream,
                bytes: (p.w * p.h * 4) as usize,
            })
        }
    }
    pub fn write(&self, bgra: &[u8], start: Duration, end: Duration) -> Result<()> {
        ensure!(bgra.len() == self.bytes);
        let ticks = |d: Duration| (d.as_nanos() / 100) as i64;
        unsafe {
            let buf = MFCreateMemoryBuffer(self.bytes as u32)?;
            let mut ptr = std::ptr::null_mut();
            buf.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), ptr, self.bytes);
            buf.Unlock()?;
            buf.SetCurrentLength(self.bytes as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buf)?;
            sample.SetSampleTime(ticks(start))?;
            sample.SetSampleDuration((ticks(end) - ticks(start)).max(1))?;
            self.writer.WriteSample(self.stream, &sample)?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        unsafe {
            self.writer.Finalize()?;
        }
        Ok(())
    }
}

pub struct Gif {
    encoder: gif::Encoder<BufWriter<File>>,
    width: usize,
    previous: Vec<u8>,
    current: Vec<u8>,
    pending: u64,
}

fn palette() -> Vec<u8> {
    let mut result = vec![];
    for index in 0..216 {
        result.extend([(index / 36) * 51, ((index / 6) % 6) * 51, (index % 6) * 51]);
    }
    for shade in 0..40 {
        result.extend([(shade * 255 / 39) as u8; 3]);
    }
    result
}

fn indexed(pixel: &[u8; 4], x: usize, y: usize) -> u8 {
    let [b, g, r, _] = *pixel;
    let lo = r.min(g).min(b);
    let hi = r.max(g).max(b);
    if hi - lo <= 10 {
        return 216 + (((u16::from(lo) + u16::from(hi)) * 39 + 255) / 510) as u8;
    }
    // Fixed ordered dithering keeps stationary areas stable between frames.
    const DITHER: [[u16; 4]; 4] = [
        [1, 27, 8, 33],
        [40, 14, 46, 20],
        [11, 36, 4, 30],
        [49, 24, 43, 17],
    ];
    let level = |v: u8| ((u16::from(v) + DITHER[y % 4][x % 4]) / 51) as u8;
    level(r) * 36 + level(g) * 6 + level(b)
}

impl Gif {
    pub fn new(path: &Path, p: Profile) -> Result<Self> {
        let mut encoder = gif::Encoder::new(
            BufWriter::new(File::create_new(path)?),
            p.w as u16,
            p.h as u16,
            &palette(),
        )?;
        encoder.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self {
            encoder,
            width: p.w as usize,
            previous: Vec::new(),
            current: Vec::new(),
            pending: 0,
        })
    }
    pub fn write(&mut self, bgra: &[u8], start: Duration, end: Duration) -> Result<()> {
        let width = self.width;
        let pixels = bgra.as_chunks::<4>().0;
        self.current.clear();
        self.current.extend(
            pixels
                .iter()
                .enumerate()
                .map(|(i, c)| indexed(c, i % width, i / width)),
        );
        let cs = |t: Duration| ((t.as_millis() + 5) / 10) as u64;
        let delay = cs(end).saturating_sub(cs(start)).max(1);
        // Defer the pending frame until we know how long it was visible.
        if self.current != self.previous {
            self.flush_frame()?;
            std::mem::swap(&mut self.previous, &mut self.current);
        }
        self.pending += delay;
        if self.pending >= u16::MAX as u64 {
            self.flush_frame()?;
        }
        Ok(())
    }
    fn flush_frame(&mut self) -> Result<()> {
        while self.pending > 0 {
            let delay = self.pending.min(u16::MAX as u64) as u16;
            self.encoder.write_frame(&gif::Frame {
                width: self.width as u16,
                height: (self.previous.len() / self.width) as u16,
                delay,
                dispose: gif::DisposalMethod::Keep,
                buffer: Cow::Borrowed(&self.previous),
                ..Default::default()
            })?;
            self.pending -= u64::from(delay);
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<()> {
        self.flush_frame()?;
        self.encoder.into_inner()?.flush()?;
        Ok(())
    }
}
