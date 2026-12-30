//! Prepare a document-local WEM edit without touching other banks. The caller
//! can inspect changes against its own catalog or discard the pending edit.
use std::collections::HashMap;

use super::{BankLinks, SourceReference, WemCodec, WemInfo, layout::PairWrite};
use crate::{
    AudioSourceType, BankChunk, BnkError, ChunkId, EmbeddedMediaLocation, HierarchyBody,
    HierarchyFieldValue, HierarchyObjectLocation, MediaIndexEntry, Result, SoundBank,
};

/// A replaced payload or another entry relocated by the same DATA rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaChange {
    pub location: EmbeddedMediaLocation,
    pub before: MediaIndexEntry,
    pub after: MediaIndexEntry,
}

impl MediaChange {
    fn retarget(self, source: SourceReference) -> SourceReference {
        SourceReference {
            resource_size: source.resource_size.map(|n| {
                if self.before.size != self.after.size {
                    self.after.size
                } else {
                    n
                }
            }),
            resource_offset: source.resource_offset.map(|_| self.after.offset),
            ..source
        }
    }
}

/// An exclusive, preflighted edit. Dropping the edit cancels it. No fallible
/// operations or allocations remain when commit publishes the changes.
#[must_use = "call commit to publish the WEM replacement"]
pub struct WemReplacement<'a> {
    bank: &'a mut SoundBank,
    location: EmbeddedMediaLocation,
    pair: PairWrite,
    codec: WemCodec,
    changes: Vec<MediaChange>,
    patches: HashMap<HierarchyObjectLocation, HierarchyBody>,
    needs_review: bool,
}

impl WemReplacement<'_> {
    /// All changes to media geometry, including the selected occurrence.
    pub fn changes(&self) -> &[MediaChange] {
        &self.changes
    }

    pub fn codec(&self) -> WemCodec {
        self.codec
    }

    /// Local objects whose length or offset will be changed.
    pub fn affected_objects(&self) -> impl Iterator<Item = HierarchyObjectLocation> + '_ {
        self.patches.keys().copied()
    }

    /// An opaque hierarchy, unknown plug-in or multiple equivalent candidates
    /// prevented a definitive check. No ambiguous field will be rewritten.
    pub fn needs_review(&self) -> bool {
        self.needs_review
    }

    pub fn commit(self) {
        self.pair.apply(self.bank, self.location);
        for (location, body) in self.patches {
            let BankChunk::Hierarchy(objects) = &mut self.bank.chunks[location.chunk_index] else {
                unreachable!("an exclusive edit retains the original HIRC locations");
            };
            objects[location.object_index].body = body;
        }
    }
}

impl SoundBank {
    /// Prepare a complete WEM replacement. Resolve against pre-edit geometry
    /// and update only unambiguous local Sound and MusicTrack references.
    /// The caller owns cross-bank policy and can examine the pending changes.
    pub fn prepare_wem_replacement(
        &mut self,
        location: EmbeddedMediaLocation,
        replacement: Vec<u8>,
        alignment: u32,
    ) -> Result<WemReplacement<'_>> {
        let current = self.media_at(location)?;
        if !WemInfo::inspect(current.data).is_some_and(|w| w.is_complete()) {
            return Err(BnkError::invalid(
                "WEM replacement",
                0,
                "a complete embedded WEM is required; prefetched streams must stay synchronized",
            ));
        }
        let incoming = WemInfo::inspect(&replacement)
            .filter(WemInfo::is_complete)
            .ok_or_else(|| BnkError::invalid("WEM replacement", 0, "expected a complete WEM"))?;
        let codec = incoming.header.codec;
        let links = BankLinks::new(self);
        let target_id = current.id;
        let pair = PairWrite::prepare(self, location, replacement, alignment)?;
        let mut changes = Vec::new();
        let mut candidates: HashMap<u32, Vec<MediaChange>> = HashMap::new();
        for media in &links.media {
            let after = match &pair {
                PairWrite::Rebuild { entries, .. }
                    if media.location.index_chunk == location.index_chunk =>
                {
                    entries[media.location.entry_index]
                }
                _ => media.entry,
            };
            let change = MediaChange {
                location: media.location,
                before: media.entry,
                after,
            };
            if media.location == location || after != media.entry {
                changes.push(change);
            }
            // Only legacy sources store byte offsets. Later versions do not
            // require a lookup per shifted entry.
            if self.version().before(113) || media.entry.id == target_id {
                candidates.entry(media.entry.id).or_default().push(change);
            }
        }
        let mut patches = HashMap::new();
        let mut needs_review = self.chunks.iter().any(|chunk| match chunk {
            BankChunk::Unknown(raw) => raw.id == ChunkId::HIRC,
            BankChunk::Hierarchy(objects) => objects.iter().any(|object| match &object.body {
                HierarchyBody::Raw(_) => true,
                HierarchyBody::MusicTrack(fields) => fields.is_opaque(),
                _ => false,
            }),
            _ => false,
        });
        for source in links.sources {
            if source.source_type == AudioSourceType::Streamed {
                continue;
            }
            let Some(entries) = candidates.get(&source.media_id) else {
                continue;
            };
            let mut matches = entries
                .iter()
                .copied()
                .filter(|e| source.matches_entry(e.before));
            let Some(first) = matches.next() else {
                needs_review |= source.media_id == target_id;
                continue;
            };
            let duplicate = matches.next().is_some();
            let selected = entries
                .iter()
                .any(|c| c.location == location && source.matches_entry(c.before));
            if selected {
                if source.source_type == AudioSourceType::Prefetched {
                    return Err(BnkError::invalid(
                        "WEM replacement",
                        0,
                        "a prefetch must stay synchronized with its external WEM",
                    ));
                }
                match source.matches_codec(codec) {
                    Some(false) => {
                        return Err(BnkError::WemCodecMismatch {
                            id: target_id,
                            object: source.object_id,
                            plugin: source.plugin,
                        });
                    }
                    None => needs_review = true,
                    Some(true) => {}
                }
                needs_review |= duplicate;
            }
            if matches!(source.source_type, AudioSourceType::Unknown(_)) {
                needs_review = true;
                continue;
            }
            let updated = first.retarget(source);
            // A rewrite must be unique both before and after repacking.
            // A moved or resized entry must not capture a previously unique
            // source pointing to an untouched occurrence of the same ID.
            let ambiguous_before = duplicate
                && entries
                    .iter()
                    .any(|c| source.matches_entry(c.before) && c.retarget(source) != source);
            let ambiguous_after = !duplicate
                && entries
                    .iter()
                    .any(|c| c.location != first.location && updated.matches_entry(c.after));
            if ambiguous_before || ambiguous_after {
                return Err(BnkError::AmbiguousMedia {
                    id: source.media_id,
                    object: source.object_id,
                });
            }
            if updated == source {
                continue;
            }
            let BankChunk::Hierarchy(objects) = &self.chunks[source.object.chunk_index] else {
                unreachable!("a local reference always comes from HIRC")
            };
            let body = patches
                .entry(source.object)
                .or_insert_with(|| objects[source.object.object_index].body.clone());
            update_source(body, source, updated)?;
        }
        Ok(WemReplacement {
            bank: self,
            location,
            pair,
            codec,
            changes,
            patches,
            needs_review,
        })
    }
}

fn update_source(
    body: &mut HierarchyBody,
    source: SourceReference,
    updated: SourceReference,
) -> Result<()> {
    match body {
        HierarchyBody::Sound(sound) => {
            sound.source.resource_size = updated.resource_size;
            sound.source.resource_offset = updated.resource_offset;
        }
        HierarchyBody::MusicTrack(fields) => {
            for (name, old, new) in [
                ("resource_size", source.resource_size, updated.resource_size),
                (
                    "resource_offset",
                    source.resource_offset,
                    updated.resource_offset,
                ),
            ] {
                if let Some(new) = new
                    && old != Some(new)
                {
                    fields.replace_value(
                        &format!("sources.items[{}].{name}", source.source_index),
                        HierarchyFieldValue::U32(new),
                    )?;
                }
            }
        }
        _ => {
            return Err(BnkError::invalid(
                "WEM replacement",
                0,
                "expected Sound or MusicTrack",
            ));
        }
    }
    Ok(())
}
