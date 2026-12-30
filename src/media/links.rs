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
    pub resource_size: Option<u32>,
}

impl SourceReference {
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
                        links.add_entries(index, entries, data.len() as u64);
                    }
                }
                BankChunk::Hierarchy(objects) => links.add_sources(index, objects, bank.version()),
                _ => {}
            }
        }
        links
    }

    fn add_entries(&mut self, index_chunk: usize, entries: &[MediaIndexEntry], size: u64) {
        for (entry_index, &entry) in entries.iter().enumerate() {
            if entry.id == 0
                || entry.size == 0
                || u64::from(entry.offset) + u64::from(entry.size) > size
            {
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
            let mut add = |source_index, media_id, plugin: u32, source_type, resource_size| {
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
                    resource_size,
                });
            };
            match &object.body {
                HierarchyBody::Sound(sound) => {
                    let s = &sound.source;
                    add(0, s.resource, s.plugin, s.source_type, s.resource_size);
                }
                HierarchyBody::MusicTrack(fields) => {
                    for (i, id, plugin, mode, size) in track_sources(fields) {
                        add(
                            i,
                            id,
                            plugin,
                            AudioSourceType::from_raw(version, mode),
                            size,
                        );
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

/// Walk the decoded source records in wire order. Never iterate an untrusted
/// count or treat clip IDs and plug-in settings as additional sources.
fn track_sources(
    fields: &HierarchyFields,
) -> impl Iterator<Item = (usize, u32, u32, u32, Option<u32>)> + '_ {
    fields.fields.iter().enumerate().filter_map(|(pos, field)| {
        let prefix = field.path.strip_suffix(".plugin_id")?;
        let index = prefix
            .strip_prefix("sources.items[")?
            .strip_suffix(']')?
            .parse()
            .ok()?;
        let HierarchyFieldValue::Identifier(plugin) = field.value else {
            return None;
        };
        // At most six scalars can follow the plug-in ID in one source.
        let value = |name: &str| {
            let field = fields.fields[pos + 1..]
                .iter()
                .take(6)
                .find(|f| f.path.strip_prefix(prefix) == Some(name))?;
            match field.value {
                HierarchyFieldValue::U8(n) => Some(u32::from(n)),
                HierarchyFieldValue::U32(n) | HierarchyFieldValue::Identifier(n) => Some(n),
                _ => None,
            }
        };
        Some((
            index,
            value(".resource_id")?,
            plugin,
            value(".source_type")?,
            value(".resource_size"),
        ))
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
                        && let BankChunk::MediaIndex(entries) = self.read_chunk(index)?
                    {
                        links.add_entries(index, &entries, u64::from(data.size));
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
