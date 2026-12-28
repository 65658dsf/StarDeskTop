//! Shared NV12 decoder. Both the library preview and the standalone player
//! keep only one pending sample. Hardware frames never cross CPU memory.
use crate::mpkg;
use anyhow::{Context, Result};
use std::{path::Path, time::Duration};
use windows::{
    core::{Interface, GUID},
    Win32::{
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::Com::StructuredStorage::PROPVARIANT,
        System::Variant::VT_I8,
    },
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub struct Decoder {
    reader: IMFSourceReader,
    pub planes: Planes,
    sample: Option<(IMFSample, Duration)>,
    // Only interactive previews may discard superseded samples. Exports,
    // compatibility caches and playback without a clock retain every sample.
    pub interactive: bool,
    missed: u8,
    pub size: (u32, u32),
}
pub enum Update {
    Frame(Duration),
    Skipped,
    Wait(Duration),
    End,
}
fn seek(reader: &IMFSourceReader, time: Duration) -> Result<()> {
    unsafe {
        let mut pos = PROPVARIANT::default();
        let value = &mut *pos.Anonymous.Anonymous;
        value.vt = VT_I8;
        value.Anonymous.hVal = (time.as_micros() * 10) as i64;
        reader.SetCurrentPosition(&GUID::zeroed(), &pos)?;
    }
    Ok(())
}

impl Decoder {
    pub fn open(device: &ID3D11Device, path: &Path, scene: Option<mpkg::Member>) -> Result<Self> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 5)?;
            let a = attributes.unwrap();

            a.SetUINT32(&MF_LOW_LATENCY, 1)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(device, token)?;
            a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            let reader = match scene {
                Some(member) => mpkg::video_reader(path, member, "video/mp4", Some(&a))?,
                None => mpkg::source_reader(path, Some(&a))?,
            };
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let native = reader.GetNativeMediaType(VIDEO, 0)?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            let (w, h) = ((w & !1).max(2), (h & !1).max(2));

            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            output.SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(w) << 32) | u64::from(h))?;
            reader
                .SetCurrentMediaType(VIDEO, None, &output)
                .context("Windows 不支持该视频编码或分辨率")?;
            Ok(Self {
                reader,

                planes: Planes::new(device, w, h)?,
                sample: None,
                interactive: false,
                missed: 0,
                size: (w, h),
            })
        }
    }
    pub fn seek(&mut self, time: Duration) -> Result<()> {
        seek(&self.reader, time)?;
        self.sample = None;
        self.missed = 0;
        Ok(())
    }
    pub fn advance(
        &mut self,
        ctx: &ID3D11DeviceContext,
        elapsed: Option<Duration>,
        present: impl FnOnce(Duration) -> bool,
    ) -> Result<Update> {
        unsafe {
            if self.sample.is_none() {
                let (mut flags, mut ts, mut sample) = (0, 0, None);
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.seek(Duration::ZERO)?;
                    return Ok(Update::End);
                }
                let Some(sample) = sample else {
                    return Ok(Update::Wait(Duration::from_millis(2)));
                };
                let pts = Duration::from_micros((ts.max(0) / 10) as u64);

                self.sample = Some((sample, pts));
            }
            let (sample, time) = self.sample.as_ref().unwrap();
            let time = *time;
            if let Some(delay) = elapsed
                .and_then(|v| time.checked_sub(v))
                .filter(|v| !v.is_zero())
            {
                return Ok(Update::Wait(delay));
            }
            // Avoid a burst of obsolete presents after a slow window move
            // or device stall. Preserve long variable-rate frames and force
            // progress even when decoding itself cannot keep up.
            let late = elapsed.unwrap_or_default().saturating_sub(time);
            if self.interactive
                && late >= Duration::from_millis(33)
                && self.missed < 6
                && sample
                    .GetSampleDuration()
                    .is_ok_and(|ticks| ticks > 0 && late.as_nanos() >= ticks as u128 * 100)
            {
                self.missed += 1;
                self.sample = None;
                return Ok(Update::Skipped);
            }
            self.missed = 0;
            // The decoder must advance through interdependent video frames.
            // Under a playback cap, skip the texture copy (or CPU upload) for
            // samples which will never be displayed.
            if !present(time) {
                self.sample = None;
                return Ok(Update::Skipped);
            }
            let (w, h) = self.size;
            let buffer = sample.GetBufferByIndex(0)?;
            if let Ok(src) = buffer.cast::<IMFDXGIBuffer>() {
                let mut ptr = std::ptr::null_mut();
                src.GetResource(&ID3D11Texture2D::IID, &mut ptr)?;
                let frame = ID3D11Texture2D::from_raw(ptr);
                ctx.CopySubresourceRegion(
                    &self.planes.tex,
                    0,
                    0,
                    0,
                    0,
                    &frame,
                    src.GetSubresourceIndex()?,
                    Some(&D3D11_BOX {
                        right: w,
                        bottom: h,
                        back: 1,
                        ..Default::default()
                    }),
                );
            } else {
                let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut ptr, None, Some(&mut len))?;
                if len >= w * h * 3 / 2 {
                    ctx.UpdateSubresource(&self.planes.tex, 0, None, ptr.cast(), w, 0);
                }
                buffer.Unlock()?;
                anyhow::ensure!(len >= w * h * 3 / 2, "帧数据不完整");
            }

            self.sample = None;
            Ok(Update::Frame(time))
        }
    }
}
pub struct Planes {
    tex: ID3D11Texture2D,
    pub views: [Option<ID3D11ShaderResourceView>; 2],
    pub shader: ID3D11PixelShader,
}
impl Planes {
    fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let mut tex = None;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut tex),
            )?;
            let tex = tex.unwrap();
            let mut views = [None, None];
            for (idx, fmt) in [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]
                .into_iter()
                .enumerate()
            {
                let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: fmt,
                    ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                        },
                    },
                };
                device.CreateShaderResourceView(&tex, Some(&desc), Some(&mut views[idx]))?;
            }
            let mut ps = None;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/video.cso")),
                None,
                Some(&mut ps),
            )?;
            Ok(Self {
                tex,
                views,
                shader: ps.unwrap(),
            })
        }
    }
}
