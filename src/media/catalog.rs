//! Cross-bank lookup. The caller supplies stable document keys and chooses
//! which files share a namespace, such as a single RSB or language pack.
use super::{BankLinks, MediaEntry, SourceReference};
use std::collections::HashMap;

/// Parse a decimal Wwise media ID from the last component of an archive path.
pub fn external_media_id(path: &str) -> Option<u32> {
    let (stem, extension) = path.rsplit(['/', '\\']).next()?.rsplit_once('.')?;
    if !extension.eq_ignore_ascii_case("wem") || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok().filter(|id| *id != 0)
}

/// An append-only, rebuildable index of references, embedded occurrences
/// and candidate external files. Duplicate IDs are deliberately retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaCatalog<K> {
    media: HashMap<u32, Vec<(K, MediaEntry)>>,
    sources: HashMap<u32, Vec<(K, SourceReference)>>,
    files: HashMap<u32, Vec<K>>,
}

impl<K> Default for MediaCatalog<K> {
    fn default() -> Self {
        Self {
            media: HashMap::new(),
            sources: HashMap::new(),
            files: HashMap::new(),
        }
    }
}

impl<K: Copy> MediaCatalog<K> {
    pub fn add_bank(&mut self, key: K, links: &BankLinks) {
        for &entry in &links.media {
            self.media
                .entry(entry.entry.id)
                .or_default()
                .push((key, entry));
        }
        for &source in &links.sources {
            self.sources
                .entry(source.media_id)
                .or_default()
                .push((key, source));
        }
    }

    /// Register a numbered WEM. Returns its ID or None for unrelated paths.
    pub fn add_external(&mut self, key: K, path: &str) -> Option<u32> {
        let id = external_media_id(path)?;
        self.files.entry(id).or_default().push(key);
        Some(id)
    }

    pub fn media(&self, id: u32) -> &[(K, MediaEntry)] {
        self.media.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn references(&self, id: u32) -> &[(K, SourceReference)] {
        self.sources.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    /// Validate candidate bytes with [`super::matches_external_wem`] for a
    /// prefetched source. A streamed-only source has no prefix to compare.
    pub fn external(&self, id: u32) -> &[K] {
        self.files.get(&id).map(Vec::as_slice).unwrap_or_default()
    }
}
