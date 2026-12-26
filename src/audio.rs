//! Optional PCM output. Previews and muted videos never open an audio device.
use anyhow::{ensure, Result};
use std::{collections::VecDeque, path::Path, time::Duration};
use windows::{
    core::PSTR,
    Win32::{
        Media::{Audio::*, MediaFoundation::*},
        System::Com::CoTaskMemFree,
    },
};
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const HEADER: u32 = std::mem::size_of::<WAVEHDR>() as u32;

struct Chunk {
    header: Box<WAVEHDR>,
    _pcm: Vec<u8>,
}
pub struct Audio {
    reader: IMFSourceReader,
    device: HWAVEOUT,
    queue: VecDeque<Chunk>,
    end: bool,
}
impl Audio {
    pub fn open(path: &Path, at: Duration) -> Result<Self> {
        unsafe {
            let reader = crate::mpkg::source_reader(path, None)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(AUDIO, true)?;
            let target = MFCreateMediaType()?;
            target.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            target.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            target.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            reader.SetCurrentMediaType(AUDIO, None, &target)?;
            let format = reader.GetCurrentMediaType(AUDIO)?;
            if !at.is_zero() {
                seek(&reader, at)?;
            }
            let mut wave = std::ptr::null_mut();
            MFCreateWaveFormatExFromMFMediaType(&format, &mut wave, None, 0)?;
            let mut device = HWAVEOUT::default();
            let status = waveOutOpen(
                Some(&mut device),
                WAVE_MAPPER,
                wave,
                None,
                None,
                CALLBACK_NULL,
            );
            CoTaskMemFree(Some(wave.cast()));
            ensure!(status == 0, "无法打开音频输出");
            Ok(Self {
                reader,
                device,
                queue: VecDeque::new(),
                end: false,
            })
        }
    }
    pub fn pause(&self, on: bool) {
        unsafe {
            if on {
                waveOutPause(self.device);
            } else {
                waveOutRestart(self.device);
            }
        }
    }
    pub fn pump(&mut self) -> Result<()> {
        unsafe {
            while let Some(front) = self.queue.front_mut() {
                if waveOutUnprepareHeader(self.device, &mut *front.header, HEADER) != 0 {
                    break;
                }
                self.queue.pop_front();
            }
            while !self.end && self.queue.len() < 5 {
                let (mut flags, mut sample) = (0, None);
                self.reader.ReadSample(
                    AUDIO,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )?;
                self.end = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                let Some(sample) = sample else { break };
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut ptr, None, Some(&mut len))?;
                let mut pcm = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                buffer.Unlock()?;
                let mut header = Box::new(WAVEHDR {
                    lpData: PSTR(pcm.as_mut_ptr()),
                    dwBufferLength: len,
                    ..Default::default()
                });
                ensure!(
                    waveOutPrepareHeader(self.device, &mut *header, HEADER) == 0,
                    "音频缓冲区不可用"
                );
                if waveOutWrite(self.device, &mut *header, HEADER) != 0 {
                    waveOutUnprepareHeader(self.device, &mut *header, HEADER);
                    anyhow::bail!("音频播放失败");
                }
                self.queue.push_back(Chunk { header, _pcm: pcm });
            }
            Ok(())
        }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.device);
            for item in &mut self.queue {
                waveOutUnprepareHeader(self.device, &mut *item.header, HEADER);
            }
            waveOutClose(self.device);
        }
    }
}
pub fn seek(reader: &IMFSourceReader, time: Duration) -> Result<()> {
    use windows::{
        core::GUID,
        Win32::System::{Com::StructuredStorage::PROPVARIANT, Variant::VT_I8},
    };
    unsafe {
        let mut pos = PROPVARIANT::default();
        let value = &mut *pos.Anonymous.Anonymous;
        value.vt = VT_I8;
        value.Anonymous.hVal = (time.as_micros() * 10) as i64;
        reader.SetCurrentPosition(&GUID::zeroed(), &pos)?;
    }
    Ok(())
}
