//! Owned and borrowed embedded-media helpers.

mod catalog;
mod edit;
mod inspect;
mod layout;
mod links;
mod pair;

use layout::{PairWrite, build_media_pair};
pub(crate) use pair::{missing_data, validate_media_pairs};

pub use catalog::{MediaCatalog, external_media_id};
pub use edit::{MediaChange, WemReplacement};
pub use inspect::{MediaInfo, WemInfo, matches_external_wem};
pub use links::{BankLinks, MediaEntry, SourceReference};
pub use wwise_wem::WemCodec;

use crate::error::{BnkError, Result};
use crate::index::EmbeddedMediaLocation;
use crate::types::{BankChunk, OwnedEmbeddedMedia, SoundBank};

impl SoundBank {
    /// Replace or create the first DIDX/DATA pair.
    ///
    /// Payloads are aligned relative to the beginning of DATA. Existing banks
    /// retain their exact original padding until this method is called.
    pub fn set_embedded_media(
        &mut self,
        media: impl IntoIterator<Item = OwnedEmbeddedMedia>,
        alignment: u32,
    ) -> Result<()> {
        let (entries, data) = build_media_pair(media, alignment)?;

        if let Some(index_position) = self
            .chunks
            .iter()
            .position(|chunk| matches!(chunk, BankChunk::MediaIndex(_)))
        {
            self.chunks[index_position] = BankChunk::MediaIndex(entries);
            if matches!(
                self.chunks.get(index_position + 1),
                Some(BankChunk::MediaData(_))
            ) {
                self.chunks[index_position + 1] = BankChunk::MediaData(data);
            } else {
                self.chunks
                    .insert(index_position + 1, BankChunk::MediaData(data));
            }
        } else {
            self.chunks.insert(0, BankChunk::MediaData(data));
            self.chunks.insert(0, BankChunk::MediaIndex(entries));
        }
        Ok(())
    }

    /// Replace one embedded WEM within its containing DIDX/DATA
    /// pair.
    ///
    /// Use [Self::prepare_wem_replacement] to synchronize HIRC when editing.
    /// This is the low-level counterpart to [`Self::set_embedded_media`]:
    /// duplicate media identifiers and additional DIDX/DATA pairs remain
    /// unambiguous because the caller supplies a location from
    /// [`SoundBankIndex`](crate::SoundBankIndex). Other chunks and media keep
    /// their original order and contents. The rebuilt DATA payload follows
    /// Twinning's default 16-byte alignment when `alignment` is `16`.
    ///
    /// Refuses to overwrite a prefetch or substitute a partial WEM. Full
    /// synchronized bank/stream rebuilds can use the lower-level media API.
    pub fn replace_embedded_media(
        &mut self,
        location: EmbeddedMediaLocation,
        replacement: Vec<u8>,
        alignment: u32,
    ) -> Result<()> {
        location.check_pair()?;
        let (entries, data) = self.media_pair(location.index_chunk)?;
        let entry = location.entry(entries)?;
        let current = MediaInfo::inspect(&data[entry.data_range(data.len())?]);
        if current.is_prefetch()
            || BankLinks::new(self).sources.iter().any(|source| {
                source.source_type == crate::AudioSourceType::Prefetched
                    && source.matches_entry(entry)
            })
        {
            return Err(BnkError::invalid(
                "WEM replacement",
                0,
                "a prefetch must stay synchronized with its external WEM",
            ));
        }
        let incoming = MediaInfo::inspect(&replacement);
        if incoming.is_prefetch()
            || matches!(incoming, MediaInfo::InvalidWem)
            || matches!(current, MediaInfo::Wem(_))
                && !matches!(&incoming, MediaInfo::Wem(wem) if wem.is_complete())
        {
            return Err(BnkError::invalid(
                "WEM replacement",
                0,
                "expected a complete WEM, not a partial or malformed stream",
            ));
        }

        PairWrite::prepare(self, location, replacement, alignment)?.apply(self, location);
        Ok(())
    }
}
