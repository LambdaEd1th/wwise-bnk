//! Optional private fixtures. No game files are needed by CI.
use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
mod support;

use wwise_bnk::{
    AudioSourceType, SoundBankReader, from_bytes,
    media::{BankLinks, MediaCatalog, MediaInfo, WemInfo, matches_external_wem},
    to_bytes,
};

#[test]
#[ignore = "requires BNK_PVZ2_12_7_1"]
fn pvz2_media_and_remote_references_agree() {
    let files = support::fixtures("BNK_PVZ2_12_7_1", &["bnk", "wem"]);
    let mut catalog = MediaCatalog::default();
    let mut counts = [0; 6];
    let mut partials = Vec::new();
    let mut streamed = HashMap::new();
    for (key, path) in files.iter().enumerate() {
        if catalog.add_external(key, &path.to_string_lossy()).is_some() {
            counts[0] += 1;
            continue;
        }
        let bytes = fs::read(path).unwrap();
        let bank = from_bytes(&bytes).unwrap();
        let links = BankLinks::new(&bank);
        assert_eq!(
            SoundBankReader::new(Cursor::new(&bytes))
                .unwrap()
                .read_links()
                .unwrap(),
            links
        );
        assert_eq!(
            SoundBankReader::new(Cursor::new(&bytes))
                .unwrap()
                .scan_links()
                .unwrap(),
            links,
            "source scan {}",
            path.display()
        );
        assert!(to_bytes(&bank).unwrap() == bytes);
        catalog.add_bank(key, &links);
        counts[1] += 1;
        for source in &links.sources {
            assert!(links.for_object(source.object).contains(source));
            if source.source_type == AudioSourceType::Streamed {
                *streamed.entry(source.media_id).or_insert(0) += 1;
                counts[2] += 1;
            }
        }
        for entry in links.media {
            let media = bank.media_at(entry.location).unwrap();
            match MediaInfo::inspect(media.data) {
                MediaInfo::Wem(wem) if wem.header.is_prefetch() => {
                    partials.push((key, media.id, media.data.to_vec()));
                    counts[3] += 1;
                }
                MediaInfo::Wem(wem) => {
                    assert!(wem.is_complete());
                    counts[4] += 1;
                }
                MediaInfo::Midi {
                    milli_bpm: Some(120_000),
                } => counts[5] += 1,
                other => panic!("unexpected media in {}: {other:?}", path.display()),
            }
        }
    }
    assert_eq!(counts, [731, 399, 437, 306, 4932, 2]);
    assert_eq!(streamed.len(), 368);
    for id in streamed.keys() {
        let &[file] = catalog.external(*id) else {
            panic!("missing or ambiguous WEM {id}")
        };
        let info = WemInfo::inspect(&fs::read(&files[file]).unwrap()).unwrap();
        assert!(info.is_complete());
        for (_, source) in catalog.references(*id) {
            assert_eq!(source.matches_codec(info.header.codec), Some(true));
        }
    }
    let mut cross = 0;
    for (key, id, data) in partials {
        let &[file] = catalog.external(id) else {
            panic!("missing or ambiguous prefix {id}")
        };
        assert!(matches_external_wem(
            &data,
            &fs::read(&files[file]).unwrap()
        ));
        let sources = catalog.references(id);
        assert!(!sources.is_empty());
        cross += usize::from(sources.iter().all(|(bank, _)| *bank != key));
    }
    assert_eq!(cross, 304);
}

#[test]
#[ignore = "requires BNK_PVZ2_12_7_1"]
fn local_replacement_updates_matching_sound_and_rejects_wrong_music_codec() {
    let paths = support::fixtures("BNK_PVZ2_12_7_1", &["bnk"]);
    let load = |name: &str| {
        let file = paths
            .iter()
            .find(|p| p.file_name().unwrap().eq_ignore_ascii_case(name))
            .unwrap();
        from_bytes(&fs::read(file).unwrap()).unwrap()
    };
    let mut bank = load("JOUST.BNK");
    let links = BankLinks::new(&bank);
    let media = |id| {
        links
            .media
            .iter()
            .find(|m| m.entry.id == id)
            .unwrap()
            .location
    };
    let loc = media(375649433);
    let replacement = bank.media_at(media(6917264)).unwrap().data.to_vec();
    let old = bank.media_at(loc).unwrap().data.to_vec();
    assert_ne!(old.len(), replacement.len());
    bank.prepare_wem_replacement(loc, replacement.clone(), 16)
        .unwrap()
        .commit();
    bank.validate().unwrap();
    let encoded = to_bytes(&bank).unwrap();
    let reopened = from_bytes(&encoded).unwrap();
    assert_eq!(reopened.media_at(loc).unwrap().data, replacement);
    let saved = BankLinks::new(&reopened);
    assert_eq!(
        saved,
        SoundBankReader::new(Cursor::new(&encoded))
            .unwrap()
            .read_links()
            .unwrap()
    );
    let sound = saved
        .sources
        .iter()
        .find(|s| s.object_id == 24204842)
        .unwrap();
    assert_eq!(sound.resource_size, Some(replacement.len() as u32));

    let mut track = load("LOD_WORLD_SFX.BNK");
    let before = to_bytes(&track).unwrap();
    let loc = track.build_index().embedded_media_locations(514724740)[0];
    assert!(matches!(
        track.prepare_wem_replacement(loc, old, 16),
        Err(wwise_bnk::BnkError::WemCodecMismatch { .. })
    ));
    assert!(to_bytes(&track).unwrap() == before);
}
