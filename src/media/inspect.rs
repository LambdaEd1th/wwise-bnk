//! Inspect an individual DIDX payload without decoding or copying its audio.
use std::{io::Cursor, ops::Range};
use wem_audio::{WemChunk, WemCodec, WemMetadata, WemReader};

/// Non-audio payloads sometimes occupy the same index as WEMs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaInfo {
    Wem(WemInfo),
    /// Wwise MIDI, including the older header without the MIDI signature.
    Midi {
        milli_bpm: Option<u32>,
    },
    Adm3,
    Effect,
    Empty,
    /// RIFF WAVE with a missing or malformed format/data header.
    InvalidWem,
    Unknown,
}

impl MediaInfo {
    pub fn inspect(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::Empty;
        }
        if matches!(bytes.get(..4), Some(b"RIFF" | b"RIFX")) && bytes.get(8..12) == Some(b"WAVE") {
            return match WemInfo::inspect(bytes) {
                Some(info) => Self::Wem(info),
                None => Self::InvalidWem,
            };
        }
        if bytes.starts_with(b"ADM3") {
            return Self::Adm3;
        }
        if bytes.starts_with(b"MIDI") {
            return Self::Midi { milli_bpm: None };
        }
        if is_effect(bytes) {
            return Self::Effect;
        }
        // A bare tempo float alone also matches arbitrary binary or text files.
        // Require a nonzero division, a plausible tempo and an event body.
        if let [a, b, c, d, e, f, rest @ ..] = bytes {
            let tempo = f32::from_le_bytes([*c, *d, *e, *f]);
            if rest.len() >= 4
                && (*a != 0 || *b != 0)
                && (30.0..=250.0).contains(&tempo)
                && !bytes[..10].iter().all(u8::is_ascii_graphic)
            {
                return Self::Midi {
                    milli_bpm: Some((tempo * 1000.0).round() as u32),
                };
            }
        }
        Self::Unknown
    }

    /// Unconfirmed until a complete stream matches this prefix byte for byte.
    pub fn is_prefetch(&self) -> bool {
        matches!(self, Self::Wem(wem) if wem.header.is_prefetch())
    }
}

fn is_effect(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..0x20) else {
        return false;
    };
    let word = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    // Wwise convolution impulse-response table and a second FX layout.
    (matches!(word(0), 0x400 | 0x20400)
        && word(4) == 0x800
        && word(8) != 0
        && word(12) & 0xff != 0
        && 0x30 + u64::from(word(0x1c)) * 2 <= bytes.len() as u64)
        || (word(4) == 0x44480000 && word(8) == 0x45fa0000 && word(0x1c) == 0x80)
}

/// Container metadata. Sample counts refer to the declared full stream, even
/// when the bank only stores the first packets. No codec is initialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WemInfo {
    pub header: WemMetadata,
    pub samples: Option<u64>,
    /// First valid sampler loop, in frames. End is exclusive.
    pub loop_range: Option<Range<u64>>,
}

impl WemInfo {
    pub fn inspect(bytes: &[u8]) -> Option<Self> {
        let mut reader = WemReader::new(Cursor::new(bytes)).ok()?;
        let header = reader.metadata().clone();
        let chunks = reader.chunks().clone();
        let mut field = |chunk: WemChunk, offset| {
            let mut buf = [0; 4];
            reader.read_chunk_exact(chunk, offset, &mut buf).ok()?;
            Some(u64::from(if header.endian.is_little() {
                u32::from_le_bytes(buf)
            } else {
                u32::from_be_bytes(buf)
            }))
        };
        let size = u64::from(header.declared_data_size);
        let block = u64::from(header.block_align);
        let samples = match header.codec {
            WemCodec::Pcm | WemCodec::ExtensiblePcm => size.checked_div(block),
            WemCodec::ImaAdpcm | WemCodec::PtAdpcm => {
                let channels = u64::from(header.channels);
                match block / channels {
                    n @ (36 | 260) if block.is_multiple_of(channels) => {
                        Some(size / block * ((n - 4) * 2))
                    }
                    _ => None,
                }
            }
            WemCodec::Vorbis => match chunks.vorb {
                Some(vorb) => field(vorb, 0),
                None => chunks
                    .fmt
                    .filter(|fmt| fmt.size() == 0x42)
                    .and_then(|fmt| field(fmt, 0x18)),
            },
            codec if codec.is_opus() => chunks.fmt.and_then(|fmt| field(fmt, 0x18)),
            _ => None,
        }
        .filter(|&n| n > 0);
        let loop_range = chunks.smpl.and_then(|chunk| {
            if field(chunk, 0x1c)? == 0 {
                return None;
            }
            let start = field(chunk, 0x2c)?;
            let end = match field(chunk, 0x30)? {
                0 => samples?,
                last => last + 1,
            };
            (start < end && samples.is_none_or(|count| end <= count)).then_some(start..end)
        });
        Some(Self {
            header,
            samples,
            loop_range,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        if self.header.codec.is_opus() {
            48_000
        } else {
            self.header.sample_rate
        }
    }

    /// Full duration rounded to milliseconds. With no sample count this
    /// is an estimate based on the container's average byte rate.
    pub fn duration_ms(&self) -> Option<u64> {
        let (units, rate) = match self.samples {
            Some(n) => (n, u64::from(self.sample_rate())),
            None => (
                u64::from(self.header.declared_data_size),
                u64::from(self.header.average_bytes_per_second),
            ),
        };
        (units.checked_mul(1000)?.checked_add(rate / 2)?).checked_div(rate)
    }

    /// A complete external or replacement WEM must contain its declared data.
    pub fn is_complete(&self) -> bool {
        !self.header.is_prefetch()
            && self.header.data_size != 0
            && self.header.data_offset + self.header.data_size <= self.header.declared_riff_size
    }
}

/// Verify an external file by its WEM framing, exact declared length and
/// complete stored prefix. A matching numeric filename alone is insufficient.
pub fn matches_external_wem(prefix: &[u8], candidate: &[u8]) -> bool {
    let Some(info) = WemInfo::inspect(prefix) else {
        return false;
    };
    info.header.is_prefetch()
        && info.header.declared_riff_size == candidate.len() as u64
        && candidate.len() > prefix.len()
        && candidate.starts_with(prefix)
        && WemInfo::inspect(candidate).is_some_and(|wem| wem.is_complete())
}
