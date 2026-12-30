//! Audio output: ADPCM decoder (VAG / SPU2), voice mixer, SDL2 output.
//!
//! Three independent stages, in the order of the stream:
//!
//!  1. `decode_*`: PS2 ADPCM blocks of 16 bytes -> i16 samples.
//!     Port of `ps2xRuntime/src/lib/ps2_audio_vag.cpp` (ps2recomp,
//!     GPL-3.0-or-later): same offsets, same filters, same VAGp header.
//!  2. `Mixer`: up to `MAX_VOICES` voices (24 per SPU2 core, 48 in total),
//!     read at their step (pitch), linearly resampled to 48 kHz,
//!     summed into stereo i16.
//!  3. `AudioOut`: SDL2 output loaded dynamically (S16 stereo 48 kHz,
//!     `SDL_QueueAudio`) and/or WAV file (`FFX_AUDIO_WAV`). The absence of
//!     SDL2 or of an audio device is never fatal: the mixing goes on,
//!     simply without sound.
//!
//! Attribution: the decoding algorithm is that of ps2recomp
//! (ps2xRuntime, GPL-3.0-or-later), rewritten in Rust without change of
//! semantics.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::LazyLock;

use crate::audio_clock::{diagnostic_line, ClockAudio, STATS_EVERY};
use crate::audio_buffer::{line_diagnostic_file, StatisticsFile, AudioBuffer};

/// FFX_AUDIO_CLOCK=0: exact historical path (no regulation). Default 1 (validated cold on 18/11: 0 gap, identical pitch).
pub static ACTIVE_CLOCK: LazyLock<bool> =
    LazyLock::new(|| std::env::var("FFX_AUDIO_CLOCK").map(|v| v != "0").unwrap_or(true));
/// FFX_AUDIO_STATS=1: lines `AUDIO-CLOCK ...` and `AUDIO-FILE ...` every
/// 250 VBlanks (min/max/average of the queue, flushes, overruns > 4 blocks).
pub static STATS_AUDIO: LazyLock<bool> =
    LazyLock::new(|| std::env::var("FFX_AUDIO_STATS").map(|v| v == "1").unwrap_or(false));
/// FFX_AUDIO_BUFFER=1: software anti-crackle buffer active (see
/// `audio_buffer.rs`). Default absent/0 = no buffer, historical path
/// unchanged byte for byte. Thresholds: `FFX_AUDIO_BUFFER_TARGET_MS` (default
/// 180), `_HAUT_MS` (240), `_PRIME_MS` (180), `_MAX_MS` (360).
pub static ACTIVE_BUFFER: LazyLock<bool> =
    LazyLock::new(|| std::env::var("FFX_AUDIO_BUFFER").map(|v| v == "1").unwrap_or(false));

/// Size of a PS2 ADPCM block.
pub const BLOCK_SIZE: usize = 16;
/// Samples decoded per block (14 bytes of 2 nibbles).
pub const SAMPLES_PER_BLOCK: usize = 28;
/// Size of the optional "VAGp" header.
pub const VAG_HEADER_SIZE: usize = 48;
/// Number of mixer voices (48 = the two SPU2 cores).
pub const MAX_VOICES: usize = 48;
/// Output frequency of the mixer.
pub const OUT_RATE: u32 = 48_000;
/// Native SPU2 pitch: at this value, no resampling.
pub const NATIVE_PITCH: u32 = 4096;
/// SPU2 volume scale (0 ..= 0x3FFF).
pub const VOL_MAX: u16 = 0x3FFF;

// ---------------------------------------------------------------------------
// 1. ADPCM decoder
// ---------------------------------------------------------------------------

/// Byte 1 flag: last block of the loop (or end for a one-shot).
pub const FLAG_LOOP_END: u8 = 0x01;
/// Byte 1 flag: this block is the loop point.
pub const FLAG_LOOP_START: u8 = 0x02;
/// Byte 1 flag: this block belongs to the loop region.
pub const FLAG_LOOP_REGION: u8 = 0x04;

#[inline]
fn clamp16(v: i32) -> i16 {
    if v < -32768 {
        -32768
    } else if v > 32767 {
        32767
    } else {
        v as i16
    }
}

/// Sign extension of a 4-bit nibble (0..15 -> -8..7).
#[inline]
fn sign_extend4(nibble: u8) -> i32 {
    let s = nibble & 0x0F;
    if s & 8 != 0 {
        (s as i32) - 16
    } else {
        s as i32
    }
}

/// State of the predictive filter between two blocks (the two previous samples).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VagState {
    pub s1: i16,
    pub s2: i16,
}

/// Metadata read from the header of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockInfo {
    /// Shift factor (0..=12): `sample = nibble << (12 - shift)`.
    pub shift: u8,
    /// Prediction filter 0..=4.
    pub filter: u8,
    /// Flags (loop / end).
    pub flags: u8,
}

impl BlockInfo {
    pub fn is_end(&self) -> bool {
        self.flags & FLAG_LOOP_END != 0
    }
    pub fn is_loop_start(&self) -> bool {
        self.flags & FLAG_LOOP_START != 0
    }
}

/// Decodes a 16-byte block into `out` (28 samples), chaining the
/// filter on the state `state`. Returns the metadata of the block.
///
/// `block[0]` = (filter << 4) | shift, `block[1]` = flags,
/// `block[2..16]` = 28 nibbles, low nibble first.
pub fn decode_block(block: &[u8], state: &mut VagState, out: &mut [i16; SAMPLES_PER_BLOCK]) -> BlockInfo {
    debug_assert!(block.len() >= BLOCK_SIZE);
    let mut shift = block[0] & 0x0F;
    if shift > 12 {
        shift = 9; // invalid value: behaviour of the reference
    }
    let mut filter = (block[0] >> 4) & 0x07;
    if filter > 4 {
        filter = 0;
    }
    let flags = block[1];

    for (i, slot) in out.iter_mut().enumerate() {
        let byte = block[2 + i / 2];
        let nibble = if i & 1 != 0 { byte >> 4 } else { byte & 0x0F };
        let raw = sign_extend4(nibble);
        let shifted = raw << (12 - shift);

        let old = state.s1 as i32;
        let older = state.s2 as i32;
        let filtered = match filter {
            0 => shifted,
            1 => shifted + (60 * old + 32) / 64,
            2 => shifted + (115 * old - 52 * older + 32) / 64,
            3 => shifted + (98 * old - 55 * older + 32) / 64,
            4 => shifted + (122 * old - 60 * older + 32) / 64,
            _ => shifted,
        };

        let clamped = clamp16(filtered);
        state.s2 = state.s1;
        state.s1 = clamped;
        *slot = clamped;
    }

    BlockInfo { shift, filter, flags }
}

/// Reads a big-endian u32.
fn be32(b: &[u8], off: usize) -> u32 {
    ((b[off] as u32) << 24) | ((b[off + 1] as u32) << 16) | ((b[off + 2] as u32) << 8) | b[off + 3] as u32
}

/// Result of a complete decoding of a VAG stream.
#[derive(Clone, Debug, Default)]
pub struct VagPcm {
    /// Decoded samples.
    pub samples: Vec<i16>,
    /// Frequency declared in the header (44100 if absent or zero).
    pub rate: u32,
    /// Loop start in samples, if a block carries `FLAG_LOOP_START`.
    pub loop_start: Option<usize>,
    /// Loop end (after the block that carries `FLAG_LOOP_END`).
    pub loop_end: Option<usize>,
    /// True if the stream started with the "VAGp" header.
    pub has_header: bool,
}

/// True if `data` starts with the "VAGp" header.
pub fn has_vag_header(data: &[u8]) -> bool {
    data.len() >= VAG_HEADER_SIZE && &data[0..4] == b"VAGp"
}

/// Decodes a complete VAG stream: optional "VAGp" header (size and
/// frequency in big endian) then blocks of 16 bytes.
///
/// Returns `None` for a stream too short. An absent magic header is not
/// an error: the data is then read as raw blocks, which is the case of the
/// SPU2 regions in memory.
pub fn decode_vag(data: &[u8]) -> Option<VagPcm> {
    if data.len() < BLOCK_SIZE {
        return None;
    }
    let mut out = VagPcm { rate: 44_100, ..Default::default() };
    let payload = if has_vag_header(data) {
        let size = be32(data, 0x0C) as usize;
        let rate = be32(data, 0x10);
        out.has_header = true;
        out.rate = if rate == 0 { 44_100 } else { rate };
        let avail = data.len() - VAG_HEADER_SIZE;
        let size = if size == 0 || size > avail { avail } else { size };
        &data[VAG_HEADER_SIZE..VAG_HEADER_SIZE + size]
    } else {
        data
    };

    let mut state = VagState::default();
    let mut block = [0i16; SAMPLES_PER_BLOCK];
    let mut pos = 0usize;
    while pos + BLOCK_SIZE <= payload.len() {
        let info = decode_block(&payload[pos..pos + BLOCK_SIZE], &mut state, &mut block);
        if info.is_loop_start() && out.loop_start.is_none() {
            out.loop_start = Some(out.samples.len());
        }
        out.samples.extend_from_slice(&block);
        pos += BLOCK_SIZE;
        if info.is_end() {
            out.loop_end = Some(out.samples.len());
            break;
        }
    }
    Some(out)
}

/// Encodes 28 samples into an ADPCM block, filter 0 (minimal encoder: no
/// prediction, only the shift and the rounding).
///
/// A nibble is worth `q << (12 - shift)`: the step is thus `1 << (12 - shift)` and
/// the range +/- `7 << (12 - shift)`. We keep the largest shift (hence the
/// smallest step) that still covers the peak of the block: it is the one that keeps the
/// most resolution without clipping.
pub fn encode_block(samples: &[i16; SAMPLES_PER_BLOCK], flags: u8) -> [u8; BLOCK_SIZE] {
    let mut peak: i32 = 0;
    for &s in samples.iter() {
        let a = (s as i32).abs();
        if a > peak {
            peak = a;
        }
    }
    let mut shift = 12u8;
    while shift > 0 && (7i32 << (12 - shift)) < peak {
        shift -= 1;
    }
    let step = 1i32 << (12 - shift);

    let mut block = [0u8; BLOCK_SIZE];
    block[0] = shift & 0x0F; // filter 0
    block[1] = flags;
    for (i, &s) in samples.iter().enumerate() {
        // Round to nearest, symmetric: integer division truncates towards
        // zero and would bias negative values by half a step.
        let v = s as i32;
        let q = if v >= 0 { (v + step / 2) / step } else { -((-v + step / 2) / step) };
        let q = q.clamp(-8, 7);
        let nib = (q & 0x0F) as u8;
        if i & 1 == 0 {
            block[2 + i / 2] |= nib;
        } else {
            block[2 + i / 2] |= nib << 4;
        }
    }
    block
}

/// Encodes a PCM stream into VAG with a "VAGp" header (last block marked
/// `FLAG_LOOP_END`).
pub fn encode_vag(samples: &[i16], rate: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(VAG_HEADER_SIZE + (samples.len() / SAMPLES_PER_BLOCK + 1) * BLOCK_SIZE);
    let mut header = [0u8; VAG_HEADER_SIZE];
    header[0..4].copy_from_slice(b"VAGp");
    header[4..8].copy_from_slice(&0x0000_0020u32.to_be_bytes());
    let nblocks = samples.len().div_ceil(SAMPLES_PER_BLOCK);
    let data_size = (nblocks * BLOCK_SIZE) as u32;
    header[0x0C..0x10].copy_from_slice(&data_size.to_be_bytes());
    header[0x10..0x14].copy_from_slice(&rate.to_be_bytes());
    out.extend_from_slice(&header);

    let mut i = 0usize;
    while i < samples.len() {
        let n = (samples.len() - i).min(SAMPLES_PER_BLOCK);
        let mut buf = [0i16; SAMPLES_PER_BLOCK];
        buf[..n].copy_from_slice(&samples[i..i + n]);
        let last = i + n >= samples.len();
        let flags = if last { FLAG_LOOP_END } else { 0 };
        out.extend_from_slice(&encode_block(&buf, flags));
        i += n;
    }
    out
}

// ---------------------------------------------------------------------------
// 2. Mixer
// ---------------------------------------------------------------------------

/// Playback frequency of a voice for a given step: 48 kHz x pitch / 4096.
#[inline]
pub fn pitch_to_rate(pitch: u32) -> u32 {
    ((OUT_RATE as u64 * pitch as u64) / NATIVE_PITCH as u64) as u32
}

/// One mixer voice.
#[derive(Clone, Debug, Default)]
pub struct Voice {
    /// Decoded samples of the stream in progress.
    buf: Vec<i16>,
    /// Playback position, in source samples (fractional).
    pos: f64,
    /// Position increment per output sample (= pitch / 4096).
    step: f64,
    /// Left / right volume (0 ..= 0x3FFF).
    vol_l: i32,
    vol_r: i32,
    /// Loop active (return to `loop_start` at the end of a marked block).
    looping: bool,
    loop_start: usize,
    loop_end: usize,
    /// The voice is playing.
    playing: bool,
    /// Current pitch (for `position`/diagnostic).
    pitch: u32,
}

impl Voice {
    /// True if the voice is still playing.
    pub fn is_playing(&self) -> bool {
        self.playing
    }
    /// Playback position in source samples (rounded down).
    pub fn position(&self) -> usize {
        self.pos as usize
    }
    /// Number of decoded samples loaded.
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
    /// Effective playback frequency (Hz).
    pub fn rate(&self) -> u32 {
        pitch_to_rate(self.pitch)
    }
}

/// N-voice mixer -> stereo i16 48 kHz.
pub struct Mixer {
    voices: Vec<Voice>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// Mixer of `MAX_VOICES` voices, all at rest.
    pub fn new() -> Self {
        Mixer { voices: (0..MAX_VOICES).map(|_| Voice::default()).collect() }
    }

    pub fn voices(&self) -> usize {
        self.voices.len()
    }

    fn voice(&self, i: usize) -> Option<&Voice> {
        self.voices.get(i)
    }

    /// Starts a voice: `data` is an ADPCM stream (optional VAGp header,
    /// otherwise raw blocks), `pitch` the SPU2 step (4096 = native speed),
    /// `vol` the volumes (left, right) on the 0..=0x3FFF scale.
    ///
    /// Returns `false` if the voice index is out of bounds or the stream is empty.
    pub fn key_on(&mut self, voice: usize, data: &[u8], pitch: u32, vol: (u16, u16)) -> bool {
        let Some(pcm) = decode_vag(data) else { return false };
        let Some(v) = self.voices.get_mut(voice) else { return false };
        if pcm.samples.is_empty() {
            return false;
        }
        let pitch = pitch.clamp(1, 0x3FFF * 4);
        v.loop_start = pcm.loop_start.unwrap_or(0);
        v.loop_end = pcm.loop_end.unwrap_or(pcm.samples.len());
        v.looping = pcm.loop_start.is_some();
        v.buf = pcm.samples;
        v.pos = 0.0;
        v.pitch = pitch;
        v.step = (pitch as f64) / (NATIVE_PITCH as f64);
        v.vol_l = vol.0.min(VOL_MAX) as i32;
        v.vol_r = vol.1.min(VOL_MAX) as i32;
        v.playing = true;
        true
    }

    /// Stops a voice (the data stays in place).
    pub fn key_off(&mut self, voice: usize) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.playing = false;
        }
    }

    /// True if the voice is playing.
    pub fn is_playing(&self, voice: usize) -> bool {
        self.voice(voice).map(|v| v.playing).unwrap_or(false)
    }

    /// Playback position (source samples) or 0 if the voice does not exist.
    pub fn position(&self, voice: usize) -> usize {
        self.voice(voice).map(|v| v.position()).unwrap_or(0)
    }

    /// Number of voices currently playing.
    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.playing).count()
    }

    /// Mixes the next block of `out` (interleaved left/right, 48 kHz) and
    /// overwrites it. `out` must have an even length; the last sample
    /// is ignored if it is odd.
    pub fn mix(&mut self, out: &mut [i16]) {
        let frames = out.len() / 2;
        out.fill(0);
        if frames == 0 {
            return;
        }

        for v in self.voices.iter_mut() {
            if !v.playing || v.buf.is_empty() {
                continue;
            }
            let end = if v.looping && v.loop_end > v.loop_start { v.loop_end } else { v.buf.len() };
            let last = v.buf.len() - 1;
            for f in 0..frames {
                if v.pos >= end as f64 {
                    if v.looping && v.loop_end > v.loop_start {
                        // Return to the loop point keeping the fraction.
                        let span = (v.loop_end - v.loop_start) as f64;
                        v.pos = v.loop_start as f64 + (v.pos - span).max(0.0) % span;
                    } else {
                        v.playing = false;
                        break;
                    }
                }
                let i0 = v.pos.floor() as usize;
                let i0 = i0.min(end.saturating_sub(1)).min(last);
                let frac = (v.pos - i0 as f64).clamp(0.0, 1.0);
                let s0 = v.buf[i0] as f64;
                let i1 = (i0 + 1).min(last).min(end.saturating_sub(1));
                let s1 = if i1 > i0 { v.buf[i1] as f64 } else { s0 };
                let s = s0 + (s1 - s0) * frac;

                let l = (s * v.vol_l as f64 / VOL_MAX as f64) as i32;
                let r = (s * v.vol_r as f64 / VOL_MAX as f64) as i32;
                let acc_l = out[f * 2] as i32 + l;
                let acc_r = out[f * 2 + 1] as i32 + r;
                out[f * 2] = acc_l.clamp(-32768, 32767) as i16;
                out[f * 2 + 1] = acc_r.clamp(-32768, 32767) as i16;

                v.pos += v.step;
            }
        }
    }

    /// Mixes `frames` frames into a new vector.
    pub fn render(&mut self, frames: usize) -> Vec<i16> {
        let mut buf = vec![0i16; frames * 2];
        self.mix(&mut buf);
        buf
    }
}

// ---------------------------------------------------------------------------
// 3. Output: WAV + dynamic SDL2
// ---------------------------------------------------------------------------

/// Writes a 16-bit stereo 48 kHz PCM WAV; the header is completed at
/// closing (`finish`) or at `Drop`.
pub struct WavOut {
    file: File,
    samples: u32,
    finished: bool,
}

impl WavOut {
    pub fn create<P: AsRef<Path>>(path: P) -> std::io::Result<Self> {
        let mut file = File::create(path)?;
        file.write_all(&Self::header(0))?;
        Ok(WavOut { file, samples: 0, finished: false })
    }

    fn header(data_bytes: u32) -> Vec<u8> {
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes()); // size of the fmt block
        h.extend_from_slice(&1u16.to_le_bytes()); // PCM
        h.extend_from_slice(&2u16.to_le_bytes()); // stereo
        h.extend_from_slice(&OUT_RATE.to_le_bytes());
        h.extend_from_slice(&(OUT_RATE * 2 * 2).to_le_bytes()); // bytes/s
        h.extend_from_slice(&4u16.to_le_bytes()); // block alignment
        h.extend_from_slice(&16u16.to_le_bytes()); // bits
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data_bytes.to_le_bytes());
        h
    }

    /// Adds interleaved samples.
    pub fn write(&mut self, samples: &[i16]) -> std::io::Result<()> {
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        self.file.write_all(&bytes)?;
        self.samples += samples.len() as u32;
        Ok(())
    }

    pub fn frames(&self) -> u32 {
        self.samples / 2
    }

    pub fn seconds(&self) -> f32 {
        self.frames() as f32 / OUT_RATE as f32
    }

    /// Updates the header without closing the file. To call periodically:
    /// a global output (static) is never `Drop`ped, so its header would
    /// otherwise stay at size zero.
    pub fn sync(&mut self) -> std::io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&Self::header(self.samples * 2))?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    /// Completes the header (RIFF and data sizes).
    pub fn finish(&mut self) -> std::io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let data_bytes = self.samples * 2;
        self.file.flush()?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&Self::header(data_bytes))?;
        self.file.flush()?;
        Ok(())
    }
}

impl Drop for WavOut {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// SDL2 output loaded dynamically: no development library
/// is needed, only `libSDL2-2.0.so.0` (or `libSDL2.so`) at run time.
pub struct SdlAudio {
    lib: libloading::Library,
    /// Opened device; 0 = lost, reopening pending (SDL ignores the calls on 0).
    dev: u32,
    /// Functions called at each VBlank, looked up only once.
    file_size: unsafe extern "C" fn(u32) -> u32,
    put_in_file: FnPutInFile,
    state_value: Option<unsafe extern "C" fn(u32) -> i32>,
}

type FnPutInFile = unsafe extern "C" fn(u32, *const std::ffi::c_void, u32) -> i32;
/// `SDL_GetAudioDeviceStatus`: 0 = stopped, so unplugged for a device never paused.
const SDL_AUDIO_STOPPED: i32 = 0;

const SDL_INIT_AUDIO: u32 = 0x0000_0010;
const AUDIO_S16LSB: u16 = 0x8010;

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioSpec {
    freq: i32,
    format: u16,
    channels: u8,
    silence: u8,
    samples: u16,
    padding: u16,
    size: u32,
    callback: *mut std::ffi::c_void,
    userdata: *mut std::ffi::c_void,
}

impl SdlAudio {
    /// Opens an S16 stereo 48 kHz output device (queue).
    pub fn open() -> Result<Self, String> {
        let chosen = std::env::var("FFX_PLAY_SDL").ok();
        let lib = chosen.as_deref().into_iter().chain(["libSDL2-2.0.so.0", "libSDL2.so", "SDL2.dll", "libSDL2.dylib"])
            .find_map(|n| unsafe { libloading::Library::new(n).ok() })
            .ok_or_else(|| "libSDL2-2.0.so.0 not found".to_string())?;

        unsafe {
            let init: libloading::Symbol<unsafe extern "C" fn(u32) -> i32> =
                lib.get(b"SDL_InitSubSystem\0").map_err(|e| format!("SDL_InitSubSystem: {e}"))?;
            if init(SDL_INIT_AUDIO) != 0 {
                return Err(format!("SDL_InitSubSystem(AUDIO): {}", Self::sdl_error(&lib)));
            }
            let file_size = *lib
                .get::<unsafe extern "C" fn(u32) -> u32>(b"SDL_GetQueuedAudioSize\0")
                .map_err(|e| format!("SDL_GetQueuedAudioSize: {e}"))?;
            let put_in_file =
                *lib.get::<FnPutInFile>(b"SDL_QueueAudio\0").map_err(|e| format!("SDL_QueueAudio: {e}"))?;
            let state_value = lib.get::<unsafe extern "C" fn(u32) -> i32>(b"SDL_GetAudioDeviceStatus\0").ok().map(|f| *f);
            let dev = Self::open_peripheral(&lib)?;
            Ok(SdlAudio { lib, dev, file_size, put_in_file, state_value })
        }
    }

    /// Opens the default output and starts it. No format change is allowed: SDL
    /// converts by itself if the card wants something other than 48 kHz S16 stereo.
    fn open_peripheral(lib: &libloading::Library) -> Result<u32, String> {
        unsafe {
            let open: libloading::Symbol<
                unsafe extern "C" fn(*const std::ffi::c_char, i32, *const AudioSpec, *mut AudioSpec, u32) -> u32,
            > = lib.get(b"SDL_OpenAudioDevice\0").map_err(|e| format!("SDL_OpenAudioDevice: {e}"))?;

            let want = AudioSpec {
                freq: OUT_RATE as i32,
                format: AUDIO_S16LSB,
                channels: 2,
                silence: 0,
                samples: 1024,
                padding: 0,
                size: 0,
                callback: std::ptr::null_mut(),
                userdata: std::ptr::null_mut(),
            };
            let mut have = AudioSpec { ..want };
            let dev = open(std::ptr::null(), 0, &want, &mut have, 0);
            if dev == 0 {
                return Err(format!("SDL_OpenAudioDevice: {}", Self::sdl_error(lib)));
            }
            if let Ok(unpause) = lib.get::<unsafe extern "C" fn(u32, i32)>(b"SDL_PauseAudioDevice\0") {
                unpause(dev, 0);
            }
            Ok(dev)
        }
    }

    /// True if the sound card has disappeared (headphones unplugged, sleep): SDL plays nothing on it.
    fn lost(&self) -> bool {
        self.dev == 0 || self.state_value.is_some_and(|f| unsafe { f(self.dev) } == SDL_AUDIO_STOPPED)
    }

    /// Closes the lost device and reopens the default output; true if the sound came back.
    fn reopen(&mut self) -> bool {
        self.close();
        self.dev = Self::open_peripheral(&self.lib).unwrap_or(0);
        self.dev != 0
    }

    fn close(&mut self) {
        if self.dev == 0 {
            return;
        }
        unsafe {
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(u32)>(b"SDL_CloseAudioDevice\0") {
                f(self.dev);
            }
        }
        self.dev = 0;
    }

    fn sdl_error(lib: &libloading::Library) -> String {
        unsafe {
            match lib.get::<unsafe extern "C" fn() -> *const std::ffi::c_char>(b"SDL_GetError\0") {
                Ok(f) => {
                    let p = f();
                    if p.is_null() {
                        String::new()
                    } else {
                        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                }
                Err(_) => "SDL_GetError absent".into(),
            }
        }
    }

    /// Bytes still waiting in the device queue.
    pub fn queued(&self) -> u32 {
        unsafe { (self.file_size)(self.dev) }
    }

    /// Puts `samples` (interleaved) into the device queue.
    pub fn push(&mut self, samples: &[i16]) -> bool {
        if samples.is_empty() {
            return true;
        }
        let bytes = std::mem::size_of_val(samples) as u32;
        unsafe { (self.put_in_file)(self.dev, samples.as_ptr() as *const std::ffi::c_void, bytes) == 0 }
    }
}

impl Drop for SdlAudio {
    fn drop(&mut self) {
        self.close();
        unsafe {
            if let Ok(f) = self.lib.get::<unsafe extern "C" fn(u32)>(b"SDL_QuitSubSystem\0") {
                f(SDL_INIT_AUDIO);
            }
        }
    }
}

/// Checks the presence of the sound card, in VBlanks (2 s at 50 Hz).
const PERIOD_PERIPHERAL: u64 = 100;

/// Audio output of the runtime: SDL2 if available, and/or WAV file if
/// `FFX_AUDIO_WAV=<path>` is set. Never panics.
pub struct AudioOut {
    sdl: Option<SdlAudio>,
    wav: Option<WavOut>,
    /// Message to display once (SDL absent, device absent, ...).
    pub notice: Option<String>,
    /// Frames pushed since opening.
    pub frames: u64,
    /// Regulation stage (master clock), active as soon as FFX_AUDIO_CLOCK != 0.
    clock: ClockAudio,
    /// True if the regulation is active (FFX_AUDIO_CLOCK != 0).
    active_clock: bool,
    /// True if the periodic diagnostic is active (FFX_AUDIO_STATS=1).
    stats_active: bool,
    /// VBlank counter for the diagnostic.
    vbl: u64,
    /// Software anti-crackle buffer, only if FFX_AUDIO_BUFFER=1.
    buffer_value: Option<AudioBuffer>,
    /// Statistics of the level of the destination queue (AUDIO-FILE).
    stats_file: StatisticsFile,
}

impl AudioOut {
    /// Builds an output with the state of the clock taken from the environment.
    fn new_value(sdl: Option<SdlAudio>, wav: Option<WavOut>, notice: Option<String>) -> Self {
        let buffer_value = if *ACTIVE_BUFFER { Some(AudioBuffer::from_env_value()) } else { None };
        AudioOut {
            sdl,
            wav,
            notice,
            frames: 0,
            clock: buffer_value.as_ref().map_or_else(ClockAudio::new, |t| ClockAudio::with_buffer(t.target_frames())),
            active_clock: *ACTIVE_CLOCK,
            stats_active: *STATS_AUDIO,
            vbl: 0,
            buffer_value,
            stats_file: StatisticsFile::default(),
        }
    }

    /// Opens the output according to the environment. If `FFX_AUDIO_WAV` is set,
    /// only the WAV is written (mode without sound card, used on this server);
    /// otherwise we try SDL2 and continue in silence if that fails.
    pub fn from_env() -> Self {
        if let Some(path) = std::env::var_os("FFX_AUDIO_WAV") {
            let path = std::path::PathBuf::from(path);
            match WavOut::create(&path) {
                Ok(w) => {
                    return Self::new_value(
                        None,
                        Some(w),
                        Some(format!("audio: WAV -> {}", path.display())),
                    )
                }
                Err(e) => {
                    return Self::new_value(
                        None,
                        None,
                        Some(format!("audio: WAV {} failed ({e}), silent", path.display())),
                    )
                }
            }
        }
        match SdlAudio::open() {
            Ok(s) => Self::new_value(Some(s), None, None),
            Err(e) => Self::new_value(
                None,
                None,
                Some(format!("audio: no output ({e}), continuing without sound")),
            ),
        }
    }

    /// Totally silent output (tests).
    pub fn silent() -> Self {
        AudioOut {
            sdl: None,
            wav: None,
            notice: None,
            frames: 0,
            clock: ClockAudio::new(),
            active_clock: false,
            stats_active: false,
            vbl: 0,
            buffer_value: None,
            stats_file: StatisticsFile::default(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.sdl.is_some() || self.wav.is_some()
    }

    /// Pushes an interleaved stereo block to the active output.
    ///
    /// Order of the stages: (1) measure of the level of the destination queue,
    /// (2) PI+WSOLA clock if active (sustained rate correction),
    /// (3) software buffer if `FFX_AUDIO_BUFFER=1` (anti-glitch reserve,
    ///     see `audio_buffer.rs`), (4) SDL or WAV queue.
    ///
    /// Historical paths unchanged when the buffer is absent (default):
    /// `FFX_AUDIO_CLOCK=0` writes the WAV bit-exact and queues to SDL with
    /// a skip beyond 4 blocks; the regulated path keeps its memory guard
    /// at 0.5 s. In WAV mode, the queue is simulated at the wall clock
    /// (by the buffer if it runs, otherwise by the clock; debt cleared
    /// to empty in both cases, see `audio_buffer.rs`).
    pub fn push(&mut self, samples: &[i16]) {
        self.frames += (samples.len() / 2) as u64;
        self.vbl += 1;
        if crate::frame_pacing::PASS.load(std::sync::atomic::Ordering::Relaxed) { return; }

        // Sound card lost: retry every 2 s (outside the normal path, opening blocks).
        if self.vbl % PERIOD_PERIPHERAL == 0 {
            if let Some(s) = self.sdl.as_mut() {
                if s.lost() && s.reopen() {
                    eprintln!("FFX_AUDIO: sound output reopened");
                }
            }
        }

        // --- 1. Queue level BEFORE this block (frames) -------------------
        // SDL: bytes waiting / 4 (2 channels x 2 bytes). WAV without buffer:
        // queue simulated at the wall clock by the clock. WAV with buffer:
        // queue simulated in game time by the buffer (see `push_simulate`);
        // the level read here is only used by the PI (step 2).
        // Statistics: without buffer, sample before the block (reserve 0).
        // With buffer, sample after step 4 (reserve + queue after the
        // release): a flush = nothing left waiting anywhere.
        let a_destination = self.sdl.is_some() || self.wav.is_some();
        let level_file_frames: f64 = if let Some(s) = self.sdl.as_ref() {
            (s.queued() / 4) as f64
        } else if let Some(t) = self.buffer_value.as_mut() {
            t.level_destination_simulate()
        } else if self.wav.is_some() {
            self.clock.level_file_simulated()
        } else {
            0.0
        };
        if a_destination && self.buffer_value.is_none() {
            self.stats_file.sample(level_file_frames, 0.0, false);
        }

        // --- 2. PI+WSOLA clock (if active) -------------------------------
        // With buffer, the PI holds the TOTAL at the buffer target: judged on the
        // queue alone, it let the 180 ms of reserve add to the delay.
        let reserve = self.buffer_value.as_ref().map_or(0, |t| t.frames_in_reserve());
        let clock_level = level_file_frames + reserve as f64;
        let process: Vec<i16> = if self.active_clock {
            self.clock.push_value(samples, clock_level)
        } else {
            samples.to_vec()
        };

        // --- 3. Software buffer (if FFX_AUDIO_BUFFER=1) --------------------
        // SDL: real measured level. WAV: level simulated at the wall clock
        // by the buffer itself (debt cleared when the simulated queue empties).
        let free_value: Vec<i16> = match self.buffer_value.as_mut() {
            Some(t) if self.sdl.is_some() => t.push_with_level(&process, level_file_frames),
            Some(t) => t.push_simulate(&process),
            None => process,
        };
        let frames_freed = free_value.len() / 2;

        // --- 4. Destination -----------------------------------------------
        if let Some(w) = self.wav.as_mut() {
            if frames_freed > 0 {
                let _ = w.write(&free_value);
                self.stats_file.notifier_liberation(frames_freed);
            }
            // Simulation of the queue level for AUDIO-FILE (and, in regulated mode,
            // for the PI): the frames received by the WAV. No effect on the bytes
            // written: the historical WAV path (bit-exact, buffer absent, HORLOGE=0)
            // therefore stays unchanged.
            self.clock.notifier_output(frames_freed);
        }
        if let Some(s) = self.sdl.as_mut() {
            if self.buffer_value.is_some() {
                // The buffer already bounds the release to the target: no extra
                // guard (they would contradict its latency).
                if frames_freed > 0 {
                    let _ = s.push(&free_value);
                    self.stats_file.notifier_liberation(frames_freed);
                }
            } else if self.active_clock {
                // Memory guard: if the game produces faster than the sound card
                // plays (pause, speed > 100%), the SDL queue grew without
                // end (RAM rising continuously, QA 19/11). Beyond 0.5 s waiting,
                // the block is dropped.
                if level_file_frames < (OUT_RATE as f64) * 0.5 && frames_freed > 0 {
                    let _ = s.push(&free_value);
                    self.stats_file.notifier_liberation(frames_freed);
                }
            } else {
                // Limit the latency: beyond about 4 blocks waiting, we skip.
                // (released == samples here: buffer absent, clock inactive.)
/* Unchanged history below when the buffer is absent. */
                let bytes = (samples.len() * 2) as u32;
                if s.queued() < bytes * 4 {
                    s.push(&free_value);
                    self.stats_file.notifier_liberation(frames_freed);
                }
            }
        }

        // --- 5. Statistics with buffer: reserve + queue AFTER release -
        // SDL: queue read again after the push (it includes the released frames).
        // WAV: simulated queue at the wall clock of the buffer. The total reserve+queue says
        // what is left to play: nothing (outside start-up) = audible flush.
        if a_destination {
            if let Some(t) = self.buffer_value.as_mut() {
                let level_after = if let Some(s) = self.sdl.as_ref() {
                    (s.queued() / 4) as f64
                } else {
                    t.level_destination_simulate()
                };
                let reserve = t.frames_in_reserve() as f64;
                let in_priming = t.in_priming();
                self.stats_file.sample(level_after, reserve, in_priming);
            }
        }

        if self.stats_active && self.vbl % STATS_EVERY == 0 {
            if self.active_clock {
                eprintln!("{}", diagnostic_line(&self.clock.statistics));
            }
            if a_destination {
                let stats_buffer = self.buffer_value.as_ref().map(|t| &t.statistics);
                let in_priming = self.buffer_value.as_ref().map(|t| t.in_priming()).unwrap_or(false);
                eprintln!("{}", line_diagnostic_file(&self.stats_file, stats_buffer, in_priming));
            }
        }
    }

    /// Updates the WAV header without closing the file (see `WavOut::sync`).
    pub fn sync(&mut self) {
        if let Some(w) = self.wav.as_mut() {
            let _ = w.sync();
        }
    }

    /// Closes cleanly (completes the WAV header).
    ///
    /// In WAV mode with the buffer active, the remaining reserve is first
    /// released (in order): without this, the last ~100-200 ms of the
    /// stream would disappear from the file. `sync()` deliberately does not
    /// empty the reserve (it is called at each VBlank, it would empty it
    /// permanently and cancel the pre-fill).
    pub fn finish(&mut self) {
        if let Some(t) = self.buffer_value.as_mut() {
            let rest = t.empty_out();
            if !rest.is_empty() {
                if let Some(w) = self.wav.as_mut() {
                    let _ = w.write(&rest);
                }
                if self.active_clock {
                    self.clock.notifier_output(rest.len() / 2);
                }
            }
        }
        if let Some(w) = self.wav.as_mut() {
            let _ = w.finish();
        }
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Writes `seconds` seconds of the current mixer into a WAV (test and
/// diagnostic tool, used by `FFX_AUDIO_WAV` in offline mode).
pub fn render_wav<P: AsRef<Path>>(mixer: &mut Mixer, path: P, seconds: f32) -> std::io::Result<u32> {
    let frames = (seconds * OUT_RATE as f32) as usize;
    let mut wav = WavOut::create(path)?;
    let mut buf = vec![0i16; 2048];
    let mut done = 0usize;
    while done < frames {
        let n = (frames - done).min(buf.len() / 2);
        let slice = &mut buf[..n * 2];
        mixer.mix(slice);
        wav.write(slice)?;
        done += n;
    }
    let total = wav.frames();
    wav.finish()?;
    Ok(total)
}

/// True if the file `path` starts with "RIFF" and contains "WAVEdata".
pub fn wav_ok<P: AsRef<Path>>(path: P) -> bool {
    match std::fs::read(path) {
        Ok(b) => b.len() > 44 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE" && &b[36..40] == b"data",
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests_output_buffer {
    use super::*;
    use crate::audio_buffer::ConfigurationBuffer;

    /// End to end: AudioOut (WAV, clock inactive) + active buffer.
    /// The 10 pushed blocks must be found, in order and without loss,
    /// in the WAV, including the frames still in reserve that `finish`
    /// must release (end flush). The pre-fill delays the
    /// first writes, it never loses them.
    #[test]
    fn buffer_wav_without_loss_with_flush_final() {
        let path_value = std::env::temp_dir().join("ffx_audio_buffer_flush.wav");
        let _ = std::fs::remove_file(&path_value);
        let config = ConfigurationBuffer::with_thresholds_ms(180.0, 240.0, 120.0, 360.0);
        let mut output = AudioOut {
            sdl: None,
            wav: Some(WavOut::create(&path_value).expect("test WAV")),
            notice: None,
            frames: 0,
            clock: ClockAudio::new(),
            active_clock: false,
            stats_active: false,
            vbl: 0,
            buffer_value: Some(AudioBuffer::new(config)),
            stats_file: StatisticsFile::default(),
        };
        // 10 blocks of 960 frames, a distinct value per block (verifiable order).
        let mut expected: Vec<i16> = Vec::new();
        for block_value in 0..10i16 {
            let series = vec![1000 * (block_value + 1); 960 * 2];
            expected.extend_from_slice(&series);
            output.push(&series);
        }
        output.finish();
        drop(output);
        assert_eq!(frames_output(&path_value), 9600);
        let raw = std::fs::read(&path_value).expect("readable WAV");
        let obtained: Vec<i16> = raw[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(obtained, expected, "the WAV must contain the 10 blocks in order, flush included");
    }

    /// Number of frames of the WAV (data header read back from disk).
    fn frames_output(path_value: &Path) -> u32 {
        let raw = std::fs::read(path_value).expect("readable WAV");
        u32::from_le_bytes([raw[40], raw[41], raw[42], raw[43]]) / 4
    }
}
