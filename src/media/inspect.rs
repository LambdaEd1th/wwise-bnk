//! Inspect an individual DIDX payload without decoding or copying its audio.
pub use wwise_wem::WemInfo;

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
