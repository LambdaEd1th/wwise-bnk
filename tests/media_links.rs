use std::io::Cursor;
use wwise_bnk::{
    AudioSourceSetting, AudioSourceType, BankChunk, BankHeader, BankVersion, EmbeddedMediaLocation,
    HierarchyBody, HierarchyField, HierarchyFieldValue as Value, HierarchyFields, HierarchyKind,
    HierarchyObject, OwnedEmbeddedMedia, SoundBank, SoundBankReader, SoundHierarchyObject,
    media::{BankLinks, MediaCatalog, MediaInfo, WemInfo, external_media_id, matches_external_wem},
    to_bytes,
};

#[path = "support/wem.rs"]
mod wem;
use wem::pcm;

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
    assert_eq!(links, reader.scan_links().unwrap());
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

#[test]
fn cancellation_codec_conflict_and_ambiguous_sources_never_publish_partial_edits() {
    let mut b = bank(pcm(false));
    let location = BankLinks::new(&b).media[0].location;
    let mut bad = sound(AudioSourceType::Embedded);
    let HierarchyBody::Sound(body) = &mut bad.body else {
        unreachable!()
    };
    body.source.plugin = 0x40001;
    b.chunks.push(BankChunk::Hierarchy(vec![
        sound(AudioSourceType::Embedded),
        bad,
    ]));
    let original = b.clone();
    assert!(matches!(
        b.prepare_wem_replacement(location, pcm(true), 16),
        Err(wwise_bnk::BnkError::WemCodecMismatch { .. })
    ));
    assert_eq!(b, original);
    b.chunks.pop();
    b.chunks
        .push(BankChunk::Hierarchy(vec![sound(AudioSourceType::Embedded)]));
    let original = b.clone();
    let pending = b.prepare_wem_replacement(location, pcm(true), 16).unwrap();
    assert_eq!(pending.affected_objects().count(), 1);
    drop(pending);
    assert_eq!(b, original);
    b.chunks.extend(bank(pcm(false)).chunks);
    let original = b.clone();
    assert!(matches!(
        b.prepare_wem_replacement(location, pcm(true), 16),
        Err(wwise_bnk::BnkError::AmbiguousMedia { .. })
    ));
    assert_eq!(b, original);
    let pending = b.prepare_wem_replacement(location, pcm(false), 16).unwrap();
    assert!(pending.needs_review());
}

#[test]
fn unwritable_streams_and_unknown_plugins_are_not_assumed_to_match() {
    let full = pcm(false);
    let mut b = bank(full.clone());
    let loc = BankLinks::new(&b).media[0].location;
    b.chunks.push(BankChunk::Hierarchy(vec![sound(
        AudioSourceType::Prefetched,
    )]));
    let original = b.clone();
    assert!(b.prepare_wem_replacement(loc, pcm(true), 16).is_err());
    assert!(
        b.prepare_wem_replacement(loc, full[..80].to_vec(), 16)
            .is_err()
    );
    assert_eq!(b, original);
    b.chunks.pop();
    let mut unknown = sound(AudioSourceType::Embedded);
    let HierarchyBody::Sound(body) = &mut unknown.body else {
        unreachable!()
    };
    body.source.plugin = 0x00ef0001;
    b.chunks.push(BankChunk::Hierarchy(vec![
        unknown,
        sound(AudioSourceType::Streamed),
    ]));
    let pending = b.prepare_wem_replacement(loc, pcm(true), 16).unwrap();
    assert!(pending.needs_review());
    pending.commit();
    let links = BankLinks::new(&b);
    assert_eq!(links.sources[0].resource_size, Some(pcm(true).len() as u32));
    assert_eq!(links.sources[1].resource_size, Some(full.len() as u32));
}

#[test]
fn a_new_length_must_not_make_a_unique_source_ambiguous() {
    let mut b = bank(pcm(false));
    b.chunks.extend(bank(pcm(true)).chunks);
    b.chunks
        .push(BankChunk::Hierarchy(vec![sound(AudioSourceType::Embedded)]));
    let original = b.clone();
    let loc = BankLinks::new(&b).media[0].location;
    assert!(matches!(
        b.prepare_wem_replacement(loc, pcm(true), 16),
        Err(wwise_bnk::BnkError::AmbiguousMedia { .. })
    ));
    assert_eq!(b, original);

    // Replacing the *other* occurrence can also steal an unchanged link.
    let other = BankLinks::new(&b).media[1].location;
    assert!(matches!(
        b.prepare_wem_replacement(other, pcm(false), 16),
        Err(wwise_bnk::BnkError::AmbiguousMedia { .. })
    ));
    assert_eq!(b, original);
}

#[test]
fn opaque_sources_are_preserved_and_require_review() {
    let mut b = bank(pcm(false));
    let loc = BankLinks::new(&b).media[0].location;
    let mut object = sound(AudioSourceType::Embedded);
    object.body = HierarchyBody::Raw(vec![1, 2, 3]);
    b.chunks.push(BankChunk::Hierarchy(vec![object]));
    let original = b.chunks[2].clone();
    let pending = b.prepare_wem_replacement(loc, pcm(true), 16).unwrap();
    assert!(pending.needs_review());
    assert_eq!(pending.affected_objects().count(), 0);
    pending.commit();
    assert_eq!(b.chunks[2], original);
    let BankChunk::Hierarchy(objects) = &mut b.chunks[2] else {
        unreachable!()
    };
    objects[0].kind = HierarchyKind::MusicTrack;
    objects[0].type_code = HierarchyKind::MusicTrack.code(BankVersion::V140).unwrap();
    objects[0].body = HierarchyBody::MusicTrack(HierarchyFields::from_opaque_bytes(vec![0; 5]));
    let pending = b.prepare_wem_replacement(loc, pcm(false), 16).unwrap();
    assert!(pending.needs_review());
}

#[test]
fn media_uses_wem_playback_frames_without_decoding_switch_opus() {
    let mut raw = vec![0; 68];
    raw[..4].copy_from_slice(b"RIFF");
    raw[8..16].copy_from_slice(b"WAVEfmt ");
    raw[16] = 40;
    raw[20..22].copy_from_slice(&0x3039_u16.to_le_bytes());
    raw[22] = 1;
    raw[24..28].copy_from_slice(&24_000u32.to_le_bytes());
    raw[36] = 22;
    raw[44..48].copy_from_slice(&900u32.to_le_bytes());
    raw[60..64].copy_from_slice(b"data");
    raw[64] = 22;
    raw.extend([0, 0, 0, 3, 0, 0, 0, 0, 0xf8, 0xff, 0xfe].repeat(2));
    let len = raw.len() as u32 - 8;
    raw[4..8].copy_from_slice(&len.to_le_bytes());
    let direct: wwise_wem::WemInfo = WemInfo::inspect(&raw).unwrap();
    assert_eq!(direct.header.sample_rate, 24_000);
    assert_eq!(
        (direct.samples, direct.sample_rate(), direct.duration_ms()),
        (Some(1800), 48_000, Some(38))
    );
    assert_eq!(MediaInfo::inspect(&raw), MediaInfo::Wem(direct.clone()));
    let prefix = &raw[..raw.len() - 5];
    let info = WemInfo::inspect(prefix).unwrap();
    assert_eq!(info.duration_ms(), direct.duration_ms());
    assert!(!info.is_complete());
    assert!(matches_external_wem(prefix, &raw));
}

#[test]
fn rejects_replacement_audio_extending_beyond_its_riff() {
    let mut raw = pcm(false);
    raw[4..8].copy_from_slice(&40u32.to_le_bytes());
    assert_eq!(MediaInfo::inspect(&raw), MediaInfo::InvalidWem);
}
