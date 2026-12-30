//! Compact references used by archive browsers. No DATA or HIRC bodies are retained.
use std::io::{Read, Seek};

use crate::{
    AudioSourceSetting, AudioSourceType, BankChunk, BankVersion, ChunkId, EmbeddedMediaLocation,
    HierarchyBody, HierarchyFieldValue, HierarchyFields, HierarchyKind, HierarchyObject,
    HierarchyObjectLocation, MediaIndexEntry, Result, SoundBank, SoundBankReader,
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
            0x0001_0001 => matches!(
                codec,
                WemCodec::Pcm | WemCodec::ExtensiblePcm | WemCodec::FloatPcm
            ),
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

    fn add_source(
        &mut self,
        object: HierarchyObjectLocation,
        object_id: u32,
        kind: HierarchyKind,
        s: FileSource,
    ) {
        // Generator plug-ins use a source ID but do not refer to a file.
        if s.id == 0 || s.plugin & 0xf != 1 {
            return;
        }
        self.sources.push(SourceReference {
            object,
            object_id,
            kind,
            source_index: s.index,
            media_id: s.id,
            plugin: s.plugin,
            source_type: s.mode,
            resource_offset: s.offset,
            resource_size: s.size,
        });
    }

    fn add_sources(
        &mut self,
        chunk_index: usize,
        objects: &[HierarchyObject],
        version: BankVersion,
    ) {
        for (object_index, object) in objects.iter().enumerate() {
            let location = HierarchyObjectLocation {
                chunk_index,
                object_index,
            };
            let mut add = |source| self.add_source(location, object.id, object.kind, source);
            match &object.body {
                HierarchyBody::Sound(sound) => add(FileSource::new(0, &sound.source)),
                HierarchyBody::MusicTrack(fields) => track_sources(fields, version).for_each(add),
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

struct FileSource {
    index: usize,
    id: u32,
    plugin: u32,
    mode: AudioSourceType,
    offset: Option<u32>,
    size: Option<u32>,
}

impl FileSource {
    fn new(index: usize, source: &AudioSourceSetting) -> Self {
        Self {
            index,
            id: source.resource,
            plugin: source.plugin,
            mode: source.source_type,
            offset: source.resource_offset,
            size: source.resource_size,
        }
    }
}

/// Visit each source record once. Clips and plug-in settings also carry IDs,
/// so only consider fields belonging to the same explicit source record.
fn track_sources(
    fields: &HierarchyFields,
    version: BankVersion,
) -> impl Iterator<Item = FileSource> + '_ {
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
            Some(FileSource {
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
    /// Build links with full HIRC validation, without loading DATA.
    pub fn read_links(&mut self) -> Result<BankLinks> {
        self.collect_links(false)
    }

    /// Preview candidates for unopened banks using HIRC framing and the
    /// Sound and MusicTrack source prefixes only. This skips unrelated object
    /// fields and cannot validate an entire bank. Recheck against the fully
    /// opened document before editing it.
    pub fn scan_links(&mut self) -> Result<BankLinks> {
        self.collect_links(true)
    }

    fn collect_links(&mut self, source_only: bool) -> Result<BankLinks> {
        let mut links = BankLinks::default();
        let version = self.header().version;
        for index in 0..self.chunk_locations().len() {
            let chunk = self.chunk_locations()[index];
            match chunk.id {
                ChunkId::DIDX => {
                    if let Some(data) = self.chunk_locations().get(index + 1).copied()
                        && data.id == ChunkId::DATA
                    {
                        links.add_entries(index, self.linked_index(index)?, data.size as usize);
                    }
                }
                ChunkId::HIRC if !version.is_supported() => {}
                ChunkId::HIRC if source_only => {
                    let bytes = self.read_payload(chunk)?;
                    let start = links.sources.len();
                    let result = crate::binary::scan_sources(
                        &bytes,
                        chunk.data_offset as usize,
                        version,
                        self.options,
                        |object_index, id, kind, i, source| {
                            let location = HierarchyObjectLocation {
                                chunk_index: index,
                                object_index,
                            };
                            links.add_source(location, id, kind, FileSource::new(i, &source));
                        },
                    );
                    if let Err(error) = result {
                        if !self.options.validation.is_permissive() {
                            return Err(error);
                        }
                        // A failed prefix must not leave phantom partial links.
                        links.sources.truncate(start);
                    }
                }
                ChunkId::HIRC => {
                    if let BankChunk::Hierarchy(objects) = self.read_chunk(index)? {
                        links.add_sources(index, &objects, version);
                    }
                }
                _ => {}
            }
        }
        Ok(links)
    }
}
