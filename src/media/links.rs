//! Compact references used by archive browsers. No DATA or HIRC bodies are retained.
use std::io::{Read, Seek};

use crate::{
    AudioSourceType, BankChunk, BankVersion, ChunkId, EmbeddedMediaLocation, HierarchyBody,
    HierarchyFieldValue, HierarchyFields, HierarchyKind, HierarchyObject, HierarchyObjectLocation,
    MediaIndexEntry, Result, SoundBank, SoundBankReader,
};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct MediaEntry {
    pub location: EmbeddedMediaLocation,
    pub entry: MediaIndexEntry,
}

/// One Sound or MusicTrack source. An object can reference several media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SourceReference {
    pub object: HierarchyObjectLocation,
    pub object_id: u32,
    pub kind: HierarchyKind,
    pub source_index: usize,
    pub media_id: u32,
    pub plugin: u32,
    pub source_type: AudioSourceType,
    /// Byte offset for non-streamed sources in versions through 112.
    #[cfg_attr(feature = "serde", serde(default))]
    pub resource_offset: Option<u32>,
    pub resource_size: Option<u32>,
}

impl SourceReference {
    /// Match the original DIDX geometry. An ID alone is often shared across
    /// banks or by a prefetch and a full copy of one file.
    pub fn matches_entry(&self, entry: MediaIndexEntry) -> bool {
        self.source_type != AudioSourceType::Streamed
            && self.media_id == entry.id
            && self.resource_size.is_none_or(|n| n == 0 || n == entry.size)
            && self.resource_offset.is_none_or(|n| n == entry.offset)
    }

    /// Check the codec family for a known Wwise file plug-in. A stream has
    /// no stored prefix, so callers should also require a unique media ID.
    /// Unknown platform plug-ins are left undecided.
    pub fn matches_codec(&self, codec: super::WemCodec) -> Option<bool> {
        use super::WemCodec;
        Some(match self.plugin {
            0x0001_0001 => matches!(codec, WemCodec::Pcm | WemCodec::ExtensiblePcm),
            0x0002_0001 => matches!(codec, WemCodec::ImaAdpcm | WemCodec::PtAdpcm),
            0x0004_0001 => codec == WemCodec::Vorbis,
            0x000a_0001 => codec == WemCodec::Aac,
            0x0010_0001 => false, // Wwise MIDI
            0x0011_0001 | 0x0013_0001 | 0x0014_0001 => codec.is_opus(),
            _ => return None,
        })
    }
}

/// A snapshot of the readable media and direct HIRC references in one bank.
/// Rebuild after editing the bank. Locations include all DIDX/DATA pairs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct BankLinks {
    pub media: Vec<MediaEntry>,
    pub sources: Vec<SourceReference>,
}

impl BankLinks {
    pub fn new(bank: &SoundBank) -> Self {
        let mut links = Self::default();
        for (index, chunk) in bank.chunks.iter().enumerate() {
            match chunk {
                BankChunk::MediaIndex(entries) => {
                    if let Some(BankChunk::MediaData(data)) = bank.chunks.get(index + 1) {
                        links.add_entries(index, entries, data.len());
                    }
                }
                BankChunk::Hierarchy(objects) => links.add_sources(index, objects, bank.version()),
                _ => {}
            }
        }
        links
    }

    fn add_entries(&mut self, index_chunk: usize, entries: &[MediaIndexEntry], size: usize) {
        for (entry_index, &entry) in entries.iter().enumerate() {
            if entry.id == 0 || entry.size == 0 || entry.data_range(size).is_err() {
                continue;
            }
            self.media.push(MediaEntry {
                location: EmbeddedMediaLocation {
                    index_chunk,
                    data_chunk: index_chunk + 1,
                    entry_index,
                },
                entry,
            });
        }
    }

    fn add_sources(
        &mut self,
        chunk_index: usize,
        objects: &[HierarchyObject],
        version: BankVersion,
    ) {
        for (object_index, object) in objects.iter().enumerate() {
            let mut add = |source_index,
                           media_id,
                           plugin: u32,
                           source_type,
                           resource_offset,
                           resource_size| {
                // Generator plug-ins use a source ID but do not refer to a file.
                if media_id == 0 || plugin & 0xf != 1 {
                    return;
                }
                self.sources.push(SourceReference {
                    object: HierarchyObjectLocation {
                        chunk_index,
                        object_index,
                    },
                    object_id: object.id,
                    kind: object.kind,
                    source_index,
                    media_id,
                    plugin,
                    source_type,
                    resource_offset,
                    resource_size,
                });
            };
            match &object.body {
                HierarchyBody::Sound(sound) => {
                    let s = &sound.source;
                    add(
                        0,
                        s.resource,
                        s.plugin,
                        s.source_type,
                        s.resource_offset,
                        s.resource_size,
                    );
                }
                HierarchyBody::MusicTrack(fields) => {
                    for s in track_sources(fields, version) {
                        add(s.index, s.id, s.plugin, s.mode, s.offset, s.size);
                    }
                }
                _ => {}
            }
        }
    }

    /// Sources are emitted in chunk/object order.
    pub fn for_object(&self, location: HierarchyObjectLocation) -> &[SourceReference] {
        let key = (location.chunk_index, location.object_index);
        let start = self
            .sources
            .partition_point(|s| (s.object.chunk_index, s.object.object_index) < key);
        let rest = &self.sources[start..];
        &rest[..rest.partition_point(|s| s.object == location)]
    }
}

struct TrackSource {
    index: usize,
    id: u32,
    plugin: u32,
    mode: AudioSourceType,
    offset: Option<u32>,
    size: Option<u32>,
}

/// Visit each source record once. Clips and plug-in settings also carry IDs,
/// so only consider fields belonging to the same explicit source record.
fn track_sources(
    fields: &HierarchyFields,
    version: BankVersion,
) -> impl Iterator<Item = TrackSource> + '_ {
    fn record(path: &str) -> Option<(&str, &str)> {
        path.strip_prefix("sources.items[")?.split_once("].")
    }
    fields
        .fields
        .chunk_by(|a, b| record(&a.path).map(|x| x.0) == record(&b.path).map(|x| x.0))
        .filter_map(move |fields| {
            let index = record(&fields.first()?.path)?.0.parse().ok()?;
            let (mut plugin, mut id, mut mode, mut offset, mut size) =
                (None, None, None, None, None);
            for field in fields {
                use HierarchyFieldValue::{Identifier, U8, U32};
                match (record(&field.path)?.1, &field.value) {
                    ("plugin_id", Identifier(n)) => plugin = Some(*n),
                    ("resource_id", Identifier(n)) => id = Some(*n),
                    ("source_type", U8(n)) => mode = Some(u32::from(*n)),
                    ("source_type", U32(n)) => mode = Some(*n),
                    ("resource_offset", U32(n)) => offset = Some(*n),
                    ("resource_size", U32(n)) => size = Some(*n),
                    _ => {}
                }
            }
            Some(TrackSource {
                index,
                id: id?,
                plugin: plugin?,
                mode: AudioSourceType::from_raw(version, mode?),
                offset,
                size,
            })
        })
}

impl<R: Read + Seek> SoundBankReader<R> {
    /// Index a bank inside another archive, skipping all DATA chunks and
    /// discarding each decoded HIRC immediately after collecting its sources.
    pub fn read_links(&mut self) -> Result<BankLinks> {
        let mut links = BankLinks::default();
        for index in 0..self.chunk_locations().len() {
            match self.chunk_locations()[index].id {
                ChunkId::DIDX => {
                    if let Some(data) = self.chunk_locations().get(index + 1).copied()
                        && data.id == ChunkId::DATA
                    {
                        links.add_entries(index, self.linked_index(index)?, data.size as usize);
                    }
                }
                ChunkId::HIRC => {
                    if let BankChunk::Hierarchy(objects) = self.read_chunk(index)? {
                        links.add_sources(index, &objects, self.header().version);
                    }
                }
                _ => {}
            }
        }
        Ok(links)
    }
}
