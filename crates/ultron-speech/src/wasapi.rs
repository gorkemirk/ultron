//! Win32 WASAPI shared-mode microphone capture (16 kHz mono f32 output).
//!
//! Uses `eCapture` + `eConsole` in shared mode (never `AudioCategory_Communications`), so Windows
//! never ducks Spotify, YouTube, or game audio while Ultron listens for the wake phrase.

use std::ptr;
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture,
    eConsole,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const TARGET_RATE: u32 = 16_000;

/// Linear resampler from arbitrary source sample rate to 16 kHz mono f32.
#[derive(Debug, Clone)]
pub struct LinearResampler {
    in_rate: u32,
    out_rate: u32,
    frac: f64,
    last: f32,
    initialized: bool,
}

impl LinearResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(1),
            out_rate: out_rate.max(1),
            frac: 0.0,
            last: 0.0,
            initialized: false,
        }
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.in_rate == self.out_rate {
            out.extend_from_slice(input);
            self.last = *input.last().unwrap_or(&0.0);
            self.initialized = true;
            return;
        }
        let step = f64::from(self.in_rate) / f64::from(self.out_rate);
        if !self.initialized {
            self.last = input[0];
            self.initialized = true;
        }
        let mut pos = self.frac;
        let len = input.len() as f64;
        while pos < len {
            let idx = pos.floor() as isize;
            let t = (pos - idx as f64) as f32;
            let s0 = if idx <= 0 {
                self.last
            } else {
                input[(idx - 1) as usize]
            };
            let s1 = input[(idx.max(0) as usize).min(input.len() - 1)];
            out.push(s0 + (s1 - s0) * t);
            pos += step;
        }
        self.frac = pos - len;
        self.last = *input.last().unwrap_or(&0.0);
    }
}

/// Converts normalized `[-1.0, 1.0]` f32 samples into 16-bit little-endian PCM bytes.
pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let v = (clamped * 32767.0).round() as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleFmt {
    Float32,
    Int16,
}

/// Active WASAPI shared-mode capture stream. Dropping stops and releases the microphone cleanly.
pub struct WasapiCapture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    fmt: SampleFmt,
    resampler: LinearResampler,
    mono_scratch: Vec<f32>,
}

impl WasapiCapture {
    pub fn open_default() -> Result<Self, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("IMMDeviceEnumerator: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .map_err(|e| format!("no default microphone: {e}"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("IAudioClient activate: {e}"))?;

            let fmt_ptr = client
                .GetMixFormat()
                .map_err(|e| format!("GetMixFormat: {e}"))?;
            if fmt_ptr.is_null() {
                return Err("GetMixFormat returned null".to_owned());
            }

            let wf = *fmt_ptr;
            let sample_rate = wf.nSamplesPerSec;
            let channels = (wf.nChannels as usize).max(1);
            let sample_fmt = detect_sample_format(fmt_ptr)?;

            // 100 ms shared-mode buffer (in 100-ns units).
            let hns_buffer: i64 = 1_000_000;
            let init_res =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_buffer, 0, fmt_ptr, None);
            CoTaskMemFree(Some(fmt_ptr.cast()));
            init_res.map_err(|e| format!("IAudioClient::Initialize: {e}"))?;

            let capture: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| format!("IAudioCaptureClient: {e}"))?;
            client
                .Start()
                .map_err(|e| format!("IAudioClient::Start: {e}"))?;

            Ok(Self {
                client,
                capture,
                channels,
                fmt: sample_fmt,
                resampler: LinearResampler::new(sample_rate, TARGET_RATE),
                mono_scratch: Vec::with_capacity(2048),
            })
        }
    }

    /// Reads all currently queued audio packets from WASAPI and appends 16 kHz mono f32 samples
    /// to `out_16k`. Sleeps briefly if no packet is ready yet.
    pub fn read_16k(&mut self, out_16k: &mut Vec<f32>) -> Result<(), String> {
        let mut got_any = false;
        unsafe {
            loop {
                let packet_len = self
                    .capture
                    .GetNextPacketSize()
                    .map_err(|e| format!("GetNextPacketSize: {e}"))?;
                if packet_len == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = ptr::null_mut();
                let mut frames: u32 = 0;
                let mut flags: u32 = 0;
                self.capture
                    .GetBuffer(&mut data_ptr, &mut frames, &mut flags, None, None)
                    .map_err(|e| format!("GetBuffer: {e}"))?;

                let frame_count = frames as usize;
                self.mono_scratch.clear();
                self.mono_scratch.reserve(frame_count);

                if (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
                    self.mono_scratch.resize(frame_count, 0.0);
                } else {
                    match self.fmt {
                        SampleFmt::Float32 => {
                            let total = frame_count * self.channels;
                            let slice = std::slice::from_raw_parts(data_ptr.cast::<f32>(), total);
                            for frame in slice.chunks_exact(self.channels) {
                                let sum: f32 = frame.iter().copied().sum();
                                self.mono_scratch.push(sum / self.channels as f32);
                            }
                        }
                        SampleFmt::Int16 => {
                            let total = frame_count * self.channels;
                            let slice = std::slice::from_raw_parts(data_ptr.cast::<i16>(), total);
                            for frame in slice.chunks_exact(self.channels) {
                                let sum: f32 = frame.iter().map(|&v| f32::from(v) / 32768.0).sum();
                                self.mono_scratch.push(sum / self.channels as f32);
                            }
                        }
                    }
                }

                let release_res = self.capture.ReleaseBuffer(frames);
                self.resampler.push(&self.mono_scratch, out_16k);
                got_any = true;
                release_res.map_err(|e| format!("ReleaseBuffer: {e}"))?;
            }
        }
        if !got_any {
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }
}

impl Drop for WasapiCapture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

unsafe fn detect_sample_format(fmt_ptr: *const WAVEFORMATEX) -> Result<SampleFmt, String> {
    let wf = unsafe { *fmt_ptr };
    let tag = wf.wFormatTag;
    let bits = wf.wBitsPerSample;
    if tag == WAVE_FORMAT_IEEE_FLOAT && bits == 32 {
        return Ok(SampleFmt::Float32);
    }
    if tag == WAVE_FORMAT_PCM && bits == 16 {
        return Ok(SampleFmt::Int16);
    }
    if tag as u32 == WAVE_FORMAT_EXTENSIBLE {
        let ext = unsafe { *fmt_ptr.cast::<WAVEFORMATEXTENSIBLE>() };
        // SubFormat GUID data1 == 3 -> KSDATAFORMAT_SUBTYPE_IEEE_FLOAT; 1 -> PCM.
        let sub_tag = ext.SubFormat.data1;
        if sub_tag == 3 && bits == 32 {
            return Ok(SampleFmt::Float32);
        }
        if sub_tag == 1 && bits == 16 {
            return Ok(SampleFmt::Int16);
        }
    }
    Err(format!(
        "unsupported WASAPI capture format (tag={tag}, bits={bits})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_resampler_downsamples_48khz_to_16khz() {
        let mut r = LinearResampler::new(48_000, 16_000);
        let input: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0).sin()).collect();
        let mut out = Vec::new();
        r.push(&input, &mut out);
        assert!((out.len() as i32 - 160).abs() <= 2);
    }

    #[test]
    fn f32_to_pcm16_clamps_and_encodes_little_endian() {
        let bytes = f32_to_pcm16_le(&[0.0, 1.0, -1.0]);
        assert_eq!(bytes.len(), 6);
        assert_eq!(i16::from_le_bytes([bytes[0], bytes[1]]), 0);
        assert_eq!(i16::from_le_bytes([bytes[2], bytes[3]]), 32767);
        assert_eq!(i16::from_le_bytes([bytes[4], bytes[5]]), -32767);
    }
}
