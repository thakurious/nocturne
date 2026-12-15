//! Tiny WAV writer (16-bit PCM or 32-bit float) and reader (PCM16 / float32), for dumps and tests.

use std::io::{self, Read, Write};
use std::path::Path;

fn w_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn w_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn encode(sample_rate: u32, channels: u16, samples: &[f32], float: bool) -> Vec<u8> {
    let bytes_per = if float { 4u32 } else { 2 };
    let data_len = samples.len() as u32 * bytes_per;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    w_u32(&mut v, 36 + data_len);
    v.extend_from_slice(b"WAVEfmt ");
    w_u32(&mut v, 16);
    w_u16(&mut v, if float { 3 } else { 1 });
    w_u16(&mut v, channels);
    w_u32(&mut v, sample_rate);
    w_u32(&mut v, sample_rate * channels as u32 * bytes_per);
    w_u16(&mut v, channels * bytes_per as u16);
    w_u16(&mut v, (bytes_per * 8) as u16);
    v.extend_from_slice(b"data");
    w_u32(&mut v, data_len);
    for &s in samples {
        if float {
            v.extend_from_slice(&s.to_le_bytes());
        } else {
            let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            v.extend_from_slice(&q.to_le_bytes());
        }
    }
    v
}

/// Write 16-bit PCM WAV (samples interleaved, clamped to [-1, 1]).
pub fn write_wav<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16, samples: &[f32]) -> io::Result<()> {
    if let Some(dir) = path.as_ref().parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    std::fs::File::create(path)?.write_all(&encode(sample_rate, channels, samples, false))
}

/// Write 32-bit float WAV.
pub fn write_wav_f32<P: AsRef<Path>>(path: P, sample_rate: u32, channels: u16, samples: &[f32]) -> io::Result<()> {
    if let Some(dir) = path.as_ref().parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    std::fs::File::create(path)?.write_all(&encode(sample_rate, channels, samples, true))
}

pub struct WavData {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

// W4-W5: full WAV reader supporting PCM 8/16/24/32, float32, 1-2 channels, 8-192 kHz, skipping unknown chunks.
fn parse_wav_full(bytes: &[u8]) -> io::Result<WavData> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad("not a RIFF/WAVE file"));
    }
    let (mut fmt, mut data): (Option<(u16, u16, u32, u16)>, Option<&[u8]>) = (None, None);
    let mut p = 12usize;
    while p < bytes.len() {
        if bytes.len() - p < 8 {
            return Err(bad("truncated chunk header"));
        }
        let id = &bytes[p..p + 4];
        let len = u32::from_le_bytes([bytes[p + 4], bytes[p + 5], bytes[p + 6], bytes[p + 7]]) as usize;
        let body_start = p + 8;
        let end = body_start.checked_add(len).ok_or_else(|| bad("chunk length overflow"))?;
        if end > bytes.len() {
            return Err(bad("chunk extends past end of file"));
        }
        let body = &bytes[body_start..end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(bad("fmt chunk too short"));
            }
            let tag = u16::from_le_bytes([body[0], body[1]]);
            let ch = u16::from_le_bytes([body[2], body[3]]);
            let sr = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            fmt = Some((tag, ch, sr, bits));
        } else if id == b"data" && data.is_none() {
            data = Some(body);
        }
        p = end + (len & 1);
    }
    let (tag, channels, sample_rate, bits) = fmt.ok_or_else(|| bad("missing fmt chunk"))?;
    if channels != 1 && channels != 2 {
        return Err(bad("unsupported channel count (need 1 or 2)"));
    }
    if !(8000..=192000).contains(&sample_rate) {
        return Err(bad("sample rate out of range (need 8000..192000)"));
    }
    let data = data.ok_or_else(|| bad("missing data chunk"))?;
    let bytes_per = match (tag, bits) {
        (1, 8) => 1usize,
        (1, 16) => 2,
        (1, 24) => 3,
        (1, 32) => 4,
        (3, 32) => 4,
        _ => return Err(bad("unsupported WAV encoding (need PCM 8/16/24/32 or float32)")),
    };
    let frame_bytes = bytes_per * channels as usize;
    if data.len() % frame_bytes != 0 {
        return Err(bad("data chunk length is not a whole number of frames"));
    }
    let mut samples: Vec<f32> = Vec::with_capacity(data.len() / bytes_per);
    match (tag, bits) {
        (1, 8) => {
            for &b in data {
                samples.push((b as f32 - 128.0) / 128.0);
            }
        }
        (1, 16) => {
            for c in data.chunks_exact(2) {
                samples.push(i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0);
            }
        }
        (1, 24) => {
            for c in data.chunks_exact(3) {
                let raw = (c[0] as i32) | ((c[1] as i32) << 8) | ((c[2] as i32) << 16);
                let v = if raw & 0x0080_0000 != 0 { raw - 0x0100_0000 } else { raw };
                samples.push(v as f32 / 8_388_608.0);
            }
        }
        (1, 32) => {
            for c in data.chunks_exact(4) {
                samples.push(i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0);
            }
        }
        (3, 32) => {
            for c in data.chunks_exact(4) {
                samples.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
            }
        }
        _ => unreachable!(),
    }
    Ok(WavData { sample_rate, channels, samples })
} // W4-W5

#[allow(unreachable_code)] // W4-W5
pub fn parse_wav(bytes: &[u8]) -> io::Result<WavData> {
    return parse_wav_full(bytes); // W4-W5
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad("not a RIFF/WAVE file"));
    }
    let (mut fmt, mut data): (Option<(u16, u16, u32, u16)>, Option<&[u8]>) = (None, None);
    let mut p = 12;
    while p + 8 <= bytes.len() {
        let id = &bytes[p..p + 4];
        let len = u32::from_le_bytes([bytes[p + 4], bytes[p + 5], bytes[p + 6], bytes[p + 7]]) as usize;
        let body = &bytes[p + 8..(p + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            let tag = u16::from_le_bytes([body[0], body[1]]);
            let ch = u16::from_le_bytes([body[2], body[3]]);
            let sr = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            fmt = Some((tag, ch, sr, bits));
        } else if id == b"data" {
            data = Some(body);
        }
        p += 8 + len + (len & 1);
    }
    let (tag, channels, sample_rate, bits) = fmt.ok_or_else(|| bad("missing fmt chunk"))?;
    let data = data.ok_or_else(|| bad("missing data chunk"))?;
    let samples: Vec<f32> = match (tag, bits) {
        (1, 16) => data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(),
        (3, 32) => data.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
        _ => return Err(bad("unsupported WAV encoding (need PCM16 or float32)")),
    };
    Ok(WavData { sample_rate, channels, samples })
}

pub fn read_wav<P: AsRef<Path>>(path: P) -> io::Result<WavData> {
    let mut b = Vec::new();
    std::fs::File::open(path)?.read_to_end(&mut b)?;
    parse_wav(&b)
}
