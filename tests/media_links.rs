use bnk_archive::{
    AudioSourceSetting, AudioSourceType, BankChunk, BankHeader, BankVersion, EmbeddedMediaLocation,
    HierarchyBody, HierarchyField, HierarchyFieldValue as Value, HierarchyFields, HierarchyKind,
    HierarchyObject, OwnedEmbeddedMedia, SoundBank, SoundBankReader, SoundHierarchyObject,
    media::{BankLinks, MediaCatalog, MediaInfo, WemInfo, external_media_id, matches_external_wem},
    to_bytes,
};
use std::io::Cursor;

fn pcm(looping: bool) -> Vec<u8> {
    let mut wav = b"RIFF....WAVEfmt ".to_vec();
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    if looping {
        wav.extend(b"smpl");
        wav.extend(60u32.to_le_bytes());
        let mut words = [0u32; 15];
        words[7] = 1;
        words[11] = 20;
        words[12] = 120;
        wav.extend(words.into_iter().flat_map(u32::to_le_bytes));
    }
    wav.extend(b"data");
    wav.extend(16000u32.to_le_bytes());
    wav.extend([0; 16000]);
    let size = wav.len() as u32 - 8;
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    wav
}

fn bank(data: Vec<u8>) -> SoundBank {
    let mut b = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 42,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: vec![],
    };
    b.set_embedded_media([OwnedEmbeddedMedia { id: 98, data }], 16)
        .unwrap();
    b
}

fn sound(mode: AudioSourceType) -> HierarchyObject {
    HierarchyObject {
        kind: HierarchyKind::Sound,
        type_code: 2,
        id: 33,
        body: HierarchyBody::Sound(SoundHierarchyObject {
            source: AudioSourceSetting {
                plugin: 0x10001,
                source_type: mode,
                resource: 98,
                source: None,
                resource_offset: None,
                resource_size: Some(16044),
                flags: 0,
                plugin_reserved: None,
            },
            settings: HierarchyFields::default(),
        }),
    }
}

#[test]
fn identifies_audio_loops_and_non_audio_without_decoding() {
    let raw = pcm(true);
    let info = WemInfo::inspect(&raw).unwrap();
    assert!(info.is_complete());
    assert_eq!(info.loop_range, Some(20..121));
    assert_eq!(info.duration_ms(), Some(1000));
    assert_eq!(info.samples, Some(8000));
    assert_eq!(MediaInfo::inspect(&[]), MediaInfo::Empty);
    assert_eq!(MediaInfo::inspect(b"ADM3"), MediaInfo::Adm3);
    assert_eq!(
        MediaInfo::inspect(b"MIDI"),
        MediaInfo::Midi { milli_bpm: None }
    );
    let mut midi = vec![0x01, 0x80];
    midi.extend(120f32.to_le_bytes());
    midi.extend([0; 12]);
    assert_eq!(
        MediaInfo::inspect(&midi),
        MediaInfo::Midi {
            milli_bpm: Some(120000)
        }
    );
    let mut fx = vec![0u8; 0x30];
    fx[..16].copy_from_slice(&[0, 4, 0, 0, 0, 8, 0, 0, 0x80, 0xbb, 0, 0, 1, 0, 0, 0]);
    assert_eq!(MediaInfo::inspect(&fx), MediaInfo::Effect);
    assert_eq!(MediaInfo::inspect(b"invalid"), MediaInfo::Unknown);
    assert_eq!(MediaInfo::inspect(b"RIFF....WAVE"), MediaInfo::InvalidWem);
    for end in 0..raw.len() {
        let _ = MediaInfo::inspect(&raw[..end]);
    }
}

#[test]
fn external_audio_must_match_bytes_and_declared_length() {
    let full = pcm(false);
    let pre = &full[..80];
    assert!(MediaInfo::inspect(pre).is_prefetch());
    assert!(matches_external_wem(pre, &full));
    assert!(!matches_external_wem(pre, pre));
    assert!(!matches_external_wem(&full, &full));
    assert!(!matches_external_wem(pre, &full[..full.len() - 2]));
    let mut wrong = full.clone();
    wrong[60] = 4;
    assert!(!matches_external_wem(pre, &wrong));
    wrong[60] = 0;
    wrong.push(0);
    assert!(!matches_external_wem(pre, &wrong));
    assert!(!matches_external_wem(b"garbage", &full));
}

#[test]
fn refuses_unsafe_replacements_before_modifying_any_chunk() {
    let full = pcm(false);
    let fragment = full[..80].to_vec();
    let loc = EmbeddedMediaLocation {
        index_chunk: 0,
        data_chunk: 1,
        entry_index: 0,
    };
    let mut target = bank(fragment.clone());
    let before = target.clone();
    assert!(
        target
            .replace_embedded_media(loc, full.clone(), 16)
            .is_err()
    );
    assert_eq!(target, before);
    let mut target = bank(full.clone());
    let before = target.clone();
    for invalid in [fragment, b"RIFF....WAVE".to_vec(), vec![0]] {
        assert!(target.replace_embedded_media(loc, invalid, 16).is_err());
        assert_eq!(target, before);
    }
    target.chunks.push(BankChunk::Hierarchy(vec![sound(
        AudioSourceType::Prefetched,
    )]));
    assert!(target.replace_embedded_media(loc, full, 16).is_err());
}

#[test]
fn multiple_pairs_and_banks_keep_their_own_locations() {
    let mut b = bank(pcm(false));
    b.chunks.extend(bank(pcm(true)).chunks);
    let links = BankLinks::new(&b);
    let raw = to_bytes(&b).unwrap();
    let mut reader = SoundBankReader::new(Cursor::new(raw)).unwrap();
    assert_eq!(links, reader.read_links().unwrap());
    let mut catalog = MediaCatalog::default();
    catalog.add_bank(7, &links);
    catalog.add_bank(8, &links);
    let targets = catalog.media(98);
    assert_eq!(targets.len(), 4);
    assert_eq!(targets[1].0, 7);
    assert_eq!(targets[2].0, 8);
    assert_eq!(b.media_at(targets[1].1.location).unwrap().data, pcm(true));
    let mut stale = targets[0].1.location;
    stale.data_chunk = 3;
    assert!(b.media_at(stale).is_err());
    assert_eq!(catalog.add_external(11, r"A\98.WEM"), Some(98));
    assert_eq!(catalog.add_external(12, "data/00098.wem"), Some(98));
    assert_eq!(catalog.external(98), &[11, 12]);
    for wrong in [
        "1.wem.bak",
        "0.wem",
        "track.wem",
        "+98.wem",
        "4294967296.wem",
        "3.mp3",
    ] {
        assert_eq!(external_media_id(wrong), None);
    }
}

#[test]
fn reads_track_sources_once_and_retains_version_specific_modes() {
    let mut b = bank(pcm(false));
    let mut fields = HierarchyFields::default();
    for (i, mode) in [1, 2].into_iter().enumerate() {
        for (suffix, value) in [
            ("plugin_id", Value::Identifier(0x40001)),
            ("source_type", Value::U8(mode)),
            ("resource_id", Value::Identifier(98 + i as u32)),
            ("resource_size", Value::U32(150)),
        ] {
            fields.fields.push(HierarchyField {
                path: format!("sources.items[{i}].{suffix}"),
                value,
                semantic: None,
            });
        }
    }
    b.chunks.push(BankChunk::Hierarchy(vec![
        sound(AudioSourceType::Embedded),
        HierarchyObject {
            kind: HierarchyKind::MusicTrack,
            type_code: 11,
            id: 5,
            body: HierarchyBody::MusicTrack(fields),
        },
    ]));
    let links = BankLinks::new(&b);
    assert_eq!(links.sources.len(), 3);
    assert_eq!(links.for_object(links.sources[1].object).len(), 2);
    assert_eq!(links.sources[1].source_type, AudioSourceType::Prefetched);
    assert_eq!(links.sources[2].source_type, AudioSourceType::Streamed);
    assert_eq!(links.sources[2].source_index, 1);
    let mut catalog = MediaCatalog::default();
    catalog.add_bank(7, &links);
    assert_eq!(catalog.references(98).len(), 2);
    assert_eq!(catalog.references(99)[0].1.object_id, 5);
    b.header.version = BankVersion::V88;
    assert_eq!(
        BankLinks::new(&b).sources[1].source_type,
        AudioSourceType::Streamed
    );
}
