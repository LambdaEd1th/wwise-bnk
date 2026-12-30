//! Cache DIDX tables on demand. Bulk extraction only reads each table once.
use std::collections::{HashMap, hash_map::Entry};
use std::io::{Read, Seek, SeekFrom, Write};

use super::{ChunkLocation, SoundBankReader, read_exact_at};
use crate::binary::parse_media_index;
use crate::media::missing_data;
use crate::{BnkError, ChunkId, EmbeddedMediaLocation, MediaIndexEntry, Result};

pub(super) struct CachedIndex {
    entries: Vec<MediaIndexEntry>,
    first: Option<HashMap<u32, usize>>,
}

impl CachedIndex {
    fn lookup(&mut self, id: u32) -> Option<MediaIndexEntry> {
        let first = self.first.get_or_insert_with(|| {
            let mut first = HashMap::new();
            for (index, entry) in self.entries.iter().enumerate() {
                first.entry(entry.id).or_insert(index);
            }
            first
        });
        first.get(&id).map(|&index| self.entries[index])
    }
}

struct Span {
    offset: u64,
    length: usize,
}

impl Span {
    fn new(entry: MediaIndexEntry, data: ChunkLocation) -> Result<Self> {
        let range = entry.data_range(data.size as usize)?;
        Ok(Self {
            offset: data.data_offset + range.start as u64,
            length: range.len(),
        })
    }
}

impl<R: Read + Seek> SoundBankReader<R> {
    /// Read the first occurrence of an ID without materializing DATA.
    pub fn read_embedded_media(&mut self, id: u32) -> Result<Option<Vec<u8>>> {
        self.find_media(id)?
            .map(|span| self.read_span(span))
            .transpose()
    }

    /// Stream the first occurrence of an ID. Returns false when it is absent.
    pub fn copy_embedded_media(&mut self, id: u32, output: impl Write) -> Result<bool> {
        let Some(span) = self.find_media(id)? else {
            return Ok(false);
        };
        self.copy_span(span, output)?;
        Ok(true)
    }

    /// Read the exact occurrence identified by the link index, including duplicate IDs.
    pub fn read_embedded_media_at(&mut self, location: EmbeddedMediaLocation) -> Result<Vec<u8>> {
        let span = self.span_at(location)?;
        self.read_span(span)
    }

    /// Stream a particular occurrence without allocating its payload.
    pub fn copy_embedded_media_at(
        &mut self,
        location: EmbeddedMediaLocation,
        output: impl Write,
    ) -> Result<()> {
        let span = self.span_at(location)?;
        self.copy_span(span, output)
    }

    fn data_after(&self, index: usize) -> Result<ChunkLocation> {
        self.chunks
            .get(index + 1)
            .copied()
            .filter(|c| c.id == ChunkId::DATA)
            .ok_or_else(missing_data)
    }

    fn span_at(&mut self, location: EmbeddedMediaLocation) -> Result<Span> {
        location.check_pair()?;
        let data = self.data_after(location.index_chunk)?;
        let entry = location.entry(&self.index_at(location.index_chunk)?.entries)?;
        Span::new(entry, data)
    }

    fn find_media(&mut self, id: u32) -> Result<Option<Span>> {
        for index in 0..self.chunks.len() {
            if self.chunks[index].id != ChunkId::DIDX {
                continue;
            }
            let data = self.data_after(index)?;
            if let Some(entry) = self.index_at(index)?.lookup(id) {
                return Span::new(entry, data).map(Some);
            }
        }
        Ok(None)
    }

    fn index_at(&mut self, index: usize) -> Result<&mut CachedIndex> {
        let location = self
            .chunks
            .get(index)
            .filter(|c| c.id == ChunkId::DIDX)
            .ok_or_else(|| BnkError::invalid("media index", 0, "expected a DIDX chunk"))?;
        match self.indexes.entry(index) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let mut bytes = vec![0; location.size as usize];
                read_exact_at(&mut self.source, location.data_offset, &mut bytes)?;
                // Extraction must distinguish an unreadable table from an
                // absent media ID even in preservation mode.
                let entries =
                    parse_media_index(&bytes, location.data_offset as usize, self.options)?;
                Ok(entry.insert(CachedIndex {
                    entries,
                    first: None,
                }))
            }
        }
    }

    pub(crate) fn linked_index(&mut self, index: usize) -> Result<&[MediaIndexEntry]> {
        let permissive = self.options.validation.is_permissive();
        match self.index_at(index) {
            Ok(table) => Ok(&table.entries),
            Err(error) if permissive && !matches!(error, BnkError::Io { .. }) => Ok(&[]),
            Err(error) => Err(error),
        }
    }

    fn read_span(&mut self, span: Span) -> Result<Vec<u8>> {
        let mut bytes = vec![0; span.length];
        read_exact_at(&mut self.source, span.offset, &mut bytes)?;
        Ok(bytes)
    }

    fn copy_span(&mut self, span: Span, mut output: impl Write) -> Result<()> {
        self.source
            .seek(SeekFrom::Start(span.offset))
            .map_err(|error| BnkError::io_at(span.offset, error))?;
        let mut buffer = [0_u8; 64 * 1024];
        let mut copied = 0;
        while copied < span.length {
            let amount = (span.length - copied).min(buffer.len());
            self.source
                .read_exact(&mut buffer[..amount])
                .map_err(|error| BnkError::io_at(span.offset + copied as u64, error))?;
            output
                .write_all(&buffer[..amount])
                .map_err(|error| BnkError::io_at(copied as u64, error))?;
            copied += amount;
        }
        Ok(())
    }
}
