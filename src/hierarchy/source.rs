//! Wire layout shared by Sound, MusicTrack, source scans and the writer.
use crate::{AudioSourceType, BankVersion, PackedLayout};

pub(crate) struct SourceLayout {
    pub legacy_id: bool,
    pub offset: bool,
    pub size: bool,
    pub flags: PackedLayout,
    pub plugin_reserved: bool,
}

impl SourceLayout {
    pub fn wide_mode(version: BankVersion) -> bool {
        version.before(112)
    }

    pub fn new(version: BankVersion, plugin: u32, mode: AudioSourceType) -> Self {
        let legacy_id = version.before(113);
        let stream = mode == AudioSourceType::Streamed;
        Self {
            legacy_id,
            offset: legacy_id && !stream,
            size: version.at_least(112) || !stream,
            flags: if version.before(112) {
                PackedLayout::Boolean
            } else {
                PackedLayout::Source
            },
            plugin_reserved: plugin & 0xffff >= 2,
        }
    }
}
