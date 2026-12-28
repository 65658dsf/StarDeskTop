//! WIC returns GIF frame rectangles, including transparent delta pixels.
//! Compose them on the logical screen before handing an image to the GPU.
use crate::gpu::{self, Pixels};
use anyhow::Result;
use windows::{
    core::{w, PCWSTR},
    Win32::{Graphics::Imaging::*, System::Com::StructuredStorage::*},
};

fn number(reader: Option<&IWICMetadataQueryReader>, key: PCWSTR) -> u32 {
    let Some(reader) = reader else { return 0 };
    unsafe {
        let mut value = PROPVARIANT::default();
        let result = if reader.GetMetadataByName(key, &mut value).is_ok() {
            PropVariantToUInt32WithDefault(&value, 0)
        } else {
            0
        };
        let _ = PropVariantClear(&mut value);
        result
    }
}

fn frame_delay(reader: Option<&IWICMetadataQueryReader>) -> u32 {
    let delay = number(reader, w!("/grctlext/Delay"));
    if delay == 0 {
        80
    } else {
        delay.clamp(2, 65535) * 10
    }
}

/// Read logical size and variable frame duration without decoding every image.
pub fn details(decoder: &IWICBitmapDecoder) -> Result<((u32, u32), u64)> {
    unsafe {
        let metadata = decoder.GetMetadataQueryReader()?;
        let size = (
            number(Some(&metadata), w!("/logscrdesc/Width")),
            number(Some(&metadata), w!("/logscrdesc/Height")),
        );
        let mut total = 0u64;
        for i in 0..decoder.GetFrameCount()? {
            let meta = decoder.GetFrame(i)?.GetMetadataQueryReader().ok();
            total += u64::from(frame_delay(meta.as_ref()));
        }
        Ok((size, total))
    }
}

enum Disposal {
    Keep,
    Clear { x: u32, y: u32, w: u32, h: u32 },
    Restore(Vec<u8>),
}

pub struct Canvas {
    pub image: Pixels,
    scale: f32,
    pending: Disposal,
}

impl Canvas {
    pub fn new(decoder: &IWICBitmapDecoder) -> Option<Self> {
        unsafe {
            if decoder.GetContainerFormat().ok()? != GUID_ContainerFormatGif {
                return None;
            }
            let reader = decoder.GetMetadataQueryReader().ok()?;
            let w = number(Some(&reader), w!("/logscrdesc/Width"));
            let h = number(Some(&reader), w!("/logscrdesc/Height"));
            Self::empty(w, h).ok()
        }
    }

    fn empty(w: u32, h: u32) -> Result<Self> {
        let scale = gpu::pixel_scale(w, h, 2560)?;
        let scaled = |v| ((v as f32 * scale).round() as u32).max(1);
        let (w, h) = (scaled(w), scaled(h));
        Ok(Self {
            image: Pixels {
                w,
                h,
                bytes: vec![0; (w * h * 4) as usize],
            },
            scale,
            pending: Disposal::Keep,
        })
    }

    pub fn draw(
        &mut self,
        wic: &IWICImagingFactory,
        decoder: &IWICBitmapDecoder,
        index: u32,
    ) -> Result<u32> {
        let frame = unsafe { decoder.GetFrame(index)? };
        let meta = unsafe { frame.GetMetadataQueryReader() }.ok();
        let get = |key| number(meta.as_ref(), key);
        let x = (get(w!("/imgdesc/Left")) as f32 * self.scale).round() as u32;
        let y = (get(w!("/imgdesc/Top")) as f32 * self.scale).round() as u32;
        let pixels = gpu::frame_pixels(wic, &frame, 2560, self.scale)?;
        if index == 0 {
            self.pending = Disposal::Keep;
            self.image.bytes.fill(0);
        }
        self.compose(x, y, &pixels, get(w!("/grctlext/Disposal")));
        Ok(frame_delay(meta.as_ref()))
    }

    fn compose(&mut self, x: u32, y: u32, frame: &Pixels, mode: u32) {
        let stride = self.image.w;
        let dst = &mut self.image.bytes;
        match std::mem::replace(&mut self.pending, Disposal::Keep) {
            Disposal::Keep => {}
            Disposal::Restore(saved) => *dst = saved,
            Disposal::Clear { x, y, w, h } => {
                for row in y..y + h {
                    let offset = ((row * stride + x) * 4) as usize;
                    dst[offset..offset + w as usize * 4].fill(0);
                }
            }
        }
        let w = frame.w.min(stride.saturating_sub(x));
        let h = frame.h.min(self.image.h.saturating_sub(y));
        if w == 0 || h == 0 {
            return;
        }
        self.pending = match mode {
            2 => Disposal::Clear { x, y, w, h },
            3 => Disposal::Restore(dst.clone()),
            _ => Disposal::Keep,
        };
        for row in 0..h {
            let src = (row * frame.w * 4) as usize;
            let start = (((row + y) * stride + x) * 4) as usize;
            let len = w as usize * 4;
            for (to, from) in dst[start..start + len]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(frame.bytes[src..src + len].as_chunks::<4>().0)
            {
                match from[3] {
                    0 => {}
                    255 => to.copy_from_slice(from),
                    alpha => {
                        // Linear downsampling can produce fractional premultiplied alpha.
                        for c in 0..4 {
                            to[c] = from[c].saturating_add(
                                ((to[c] as u16 * (255 - alpha as u16) + 127) / 255) as u8,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_delta_offsets_and_disposal() -> Result<()> {
        let mut canvas = Canvas::empty(2, 2)?;
        let white = Pixels {
            w: 2,
            h: 2,
            bytes: vec![255; 16],
        };
        let delta = Pixels {
            w: 2,
            h: 1,
            bytes: vec![0, 0, 0, 0, 33, 44, 55, 255],
        };
        canvas.compose(0, 0, &white, 1);
        canvas.compose(0, 1, &delta, 3);
        assert_eq!(
            &canvas.image.bytes[8..],
            &[255, 255, 255, 255, 33, 44, 55, 255]
        );
        canvas.compose(1, 0, &delta, 2);
        assert_eq!(canvas.image.bytes, white.bytes);
        canvas.compose(u32::MAX, 0, &delta, 1);
        assert_eq!(&canvas.image.bytes[4..8], &[0; 4]);
        assert_eq!(&canvas.image.bytes[8..], &[255; 8]);
        assert!(Canvas::empty(u32::MAX, u32::MAX).is_err());
        Ok(())
    }
}
