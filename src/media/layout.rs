//! Calculate a complete DIDX layout before allocating or publishing DATA.
use std::ops::Range;

use crate::{
    BankChunk, BnkError, EmbeddedMediaLocation, MediaIndexEntry, OwnedEmbeddedMedia, Result,
    SoundBank,
};

fn check_alignment(alignment: u32) -> Result<()> {
    if !alignment.is_power_of_two() {
        return Err(BnkError::invalid(
            "media alignment",
            0,
            format!("expected a non-zero power of two, found {alignment}"),
        ));
    }
    Ok(())
}

struct Layout {
    entries: Vec<MediaIndexEntry>,
    length: usize,
}

impl Layout {
    fn new(records: impl Iterator<Item = (u32, usize)>, alignment: u32) -> Result<Self> {
        check_alignment(alignment)?;
        let mask = alignment - 1;
        let mut entries = Vec::with_capacity(records.size_hint().0);
        let mut length = 0_u32;
        for (id, bytes) in records {
            if id == 0 {
                if bytes != 0 {
                    return Err(BnkError::invalid(
                        "media identifier zero",
                        0,
                        "the reserved media entry must have an empty payload",
                    ));
                }
                entries.push(MediaIndexEntry {
                    id: 0,
                    offset: 1,
                    size: 0,
                });
                continue;
            }
            let size = u32::try_from(bytes).map_err(|_| BnkError::LimitExceeded {
                resource: "media bytes",
                requested: bytes as u64,
                limit: u32::MAX as u64,
            })?;
            let offset = length.checked_add(mask).ok_or(BnkError::IntegerOverflow {
                context: "DATA alignment",
            })? & !mask;
            length = offset.checked_add(size).ok_or(BnkError::IntegerOverflow {
                context: "DATA chunk length",
            })?;
            entries.push(MediaIndexEntry { id, offset, size });
        }
        Ok(Self {
            entries,
            length: length as usize,
        })
    }

    fn assemble<'a>(
        self,
        mut payload: impl FnMut(usize) -> &'a [u8],
    ) -> Result<(Vec<MediaIndexEntry>, Vec<u8>)> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.length).map_err(|_| {
            BnkError::invalid(
                "DATA allocation",
                0,
                format!("cannot allocate {} bytes", self.length),
            )
        })?;
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.id == 0 {
                continue;
            }
            data.resize(entry.offset as usize, 0);
            data.extend_from_slice(payload(i));
        }
        debug_assert_eq!(data.len(), self.length);
        Ok((self.entries, data))
    }
}

pub(super) fn build_media_pair(
    media: impl IntoIterator<Item = OwnedEmbeddedMedia>,
    alignment: u32,
) -> Result<(Vec<MediaIndexEntry>, Vec<u8>)> {
    let media: Vec<_> = media.into_iter().collect();
    Layout::new(media.iter().map(|m| (m.id, m.data.len())), alignment)?.assemble(|i| &media[i].data)
}

pub(super) enum PairWrite {
    InPlace {
        range: Range<usize>,
        replacement: Vec<u8>,
    },
    Rebuild {
        entries: Vec<MediaIndexEntry>,
        data: Vec<u8>,
    },
}

impl PairWrite {
    pub(super) fn prepare(
        bank: &SoundBank,
        location: EmbeddedMediaLocation,
        replacement: Vec<u8>,
        alignment: u32,
    ) -> Result<Self> {
        check_alignment(alignment)?;
        location.check_pair()?;
        let (entries, data) = bank.media_pair(location.index_chunk)?;
        let target = location.entry(entries)?;
        let range = target.data_range(data.len())?;
        let mut in_place = replacement.len() == range.len();
        for (i, entry) in entries.iter().enumerate() {
            let other = entry.data_range(data.len())?;
            if entry.id != 0 && !entry.offset.is_multiple_of(alignment)
                || i != location.entry_index && other.start < range.end && range.start < other.end
            {
                in_place = false;
            }
        }
        if in_place {
            return Ok(Self::InPlace { range, replacement });
        }

        // Every original span has been checked. Borrow each unchanged range
        // straight into the single destination allocation.
        let payload = |i: usize| {
            if i == location.entry_index {
                return replacement.as_slice();
            }
            let entry = entries[i];
            let start = entry.offset as usize;
            &data[start..start + entry.size as usize]
        };
        let layout = Layout::new(
            entries.iter().enumerate().map(|(i, e)| {
                let size = if i == location.entry_index {
                    replacement.len()
                } else {
                    e.size as usize
                };
                (e.id, size)
            }),
            alignment,
        )?;
        let (entries, data) = layout.assemble(payload)?;
        Ok(Self::Rebuild { entries, data })
    }

    pub(super) fn apply(self, bank: &mut SoundBank, location: EmbeddedMediaLocation) {
        match self {
            Self::InPlace { range, replacement } => {
                let BankChunk::MediaData(data) = &mut bank.chunks[location.data_chunk] else {
                    unreachable!("the prepared pair is held exclusively until commit")
                };
                data[range].copy_from_slice(&replacement);
            }
            Self::Rebuild { entries, data } => {
                bank.chunks[location.index_chunk] = BankChunk::MediaIndex(entries);
                bank.chunks[location.data_chunk] = BankChunk::MediaData(data);
            }
        }
    }
}
