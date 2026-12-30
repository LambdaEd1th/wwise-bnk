//! Invariants shared by the owned model, editor, link index and lazy reader.
use std::ops::Range;

use crate::{
    BankChunk, BnkError, ChunkId, EmbeddedMedia, EmbeddedMediaLocation, MediaIndexEntry, Result,
    SoundBank,
};

pub(crate) fn missing_data() -> BnkError {
    BnkError::MissingChunk {
        chunk: ChunkId::DATA.0,
        context: "DIDX must be immediately followed by DATA",
    }
}

impl EmbeddedMediaLocation {
    pub(crate) fn check_pair(self) -> Result<()> {
        if self.index_chunk.checked_add(1) != Some(self.data_chunk) {
            return Err(BnkError::invalid(
                "embedded media location",
                0,
                "DIDX and DATA must be adjacent",
            ));
        }
        Ok(())
    }

    pub(crate) fn entry(self, entries: &[MediaIndexEntry]) -> Result<MediaIndexEntry> {
        entries.get(self.entry_index).copied().ok_or_else(|| {
            BnkError::invalid(
                "media index",
                0,
                "indexed DIDX entry is missing; rebuild the index after mutations",
            )
        })
    }
}

impl MediaIndexEntry {
    /// The reserved (0, 1, 0) record denotes an empty slice even in empty DATA.
    pub(crate) fn data_range(self, data_len: usize) -> Result<Range<usize>> {
        if self.id == 0 {
            if self.offset == 1 && self.size == 0 {
                return Ok(0..0);
            }
            return Err(BnkError::invalid(
                "DIDX reserved media entry",
                0,
                format!(
                    "identifier zero requires offset 1 and size 0, found offset {} and size {}",
                    self.offset, self.size
                ),
            ));
        }
        let start = self.offset as usize;
        let end = start
            .checked_add(self.size as usize)
            .ok_or(BnkError::IntegerOverflow {
                context: "DIDX media range",
            })?;
        if end > data_len {
            return Err(BnkError::MediaOutOfBounds {
                id: self.id,
                offset: self.offset,
                size: self.size,
                data_len,
            });
        }
        Ok(start..end)
    }

    fn resolve(self, data: &[u8]) -> Result<EmbeddedMedia<'_>> {
        Ok(EmbeddedMedia {
            id: self.id,
            data: &data[self.data_range(data.len())?],
        })
    }
}

pub(crate) fn validate_media_pairs(chunks: &[BankChunk]) -> Result<()> {
    for (index, chunk) in chunks.iter().enumerate() {
        if let BankChunk::MediaIndex(entries) = chunk {
            let Some(BankChunk::MediaData(data)) = chunks.get(index + 1) else {
                return Err(missing_data());
            };
            for entry in entries {
                entry.data_range(data.len())?;
            }
        }
    }
    Ok(())
}

impl SoundBank {
    pub(super) fn media_pair(&self, index: usize) -> Result<(&[MediaIndexEntry], &[u8])> {
        let Some(BankChunk::MediaIndex(entries)) = self.chunks.get(index) else {
            return Err(BnkError::invalid(
                "media index",
                0,
                "indexed chunk is not DIDX; rebuild the index after mutations",
            ));
        };
        let Some(BankChunk::MediaData(data)) = self.chunks.get(index + 1) else {
            return Err(missing_data());
        };
        Ok((entries, data))
    }

    /// Resolve the first DIDX/DATA pair into borrowed embedded WEM payloads.
    pub fn embedded_media(&self) -> Result<Vec<EmbeddedMedia<'_>>> {
        let Some(index) = self
            .chunks
            .iter()
            .position(|c| matches!(c, BankChunk::MediaIndex(_)))
        else {
            return Ok(Vec::new());
        };
        let (entries, data) = self.media_pair(index)?;
        entries.iter().map(|entry| entry.resolve(data)).collect()
    }

    /// Resolve one exact occurrence, including banks with duplicate IDs.
    pub fn media_at(&self, location: EmbeddedMediaLocation) -> Result<EmbeddedMedia<'_>> {
        location.check_pair()?;
        let (entries, data) = self.media_pair(location.index_chunk)?;
        location.entry(entries)?.resolve(data)
    }
}
