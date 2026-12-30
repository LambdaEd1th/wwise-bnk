use super::{hierarchy_object, minimal_music_track, minimal_parameter_node, opaque};
use wwise_bnk::{
    AudioSourceSetting, AudioSourceType, BankChunk, BankHeader, BankVersion, HierarchyBody,
    HierarchyKind, OwnedEmbeddedMedia, SUPPORTED_VERSIONS, SoundBank, SoundBankReader,
    SoundHierarchyObject, from_bytes, media::BankLinks, to_bytes,
};
#[path = "../support/wem.rs"]
mod wem;

fn fixture(version: BankVersion) -> SoundBank {
    let mut bank = SoundBank {
        header: BankHeader {
            version,
            id: 1,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: Vec::new(),
    };
    bank.set_embedded_media(
        [10, 20].map(|id| OwnedEmbeddedMedia {
            id,
            data: wem::pcm(false),
        }),
        16,
    )
    .unwrap();
    let mut objects = Vec::new();
    let mut sources = 2_u32.to_le_bytes().to_vec();
    for media in BankLinks::new(&bank).media {
        let entry = media.entry;
        let source = AudioSourceSetting {
            plugin: 0x10001,
            source_type: AudioSourceType::Embedded,
            resource: entry.id,
            source: version.before(113).then_some(entry.id + 500),
            resource_offset: version.before(113).then_some(entry.offset),
            resource_size: Some(entry.size),
            flags: 0,
            plugin_reserved: None,
        };
        sources.extend(source.plugin.to_le_bytes());
        sources.resize(sources.len() + if version.before(112) { 4 } else { 1 }, 0);
        sources.extend(entry.id.to_le_bytes());
        if let Some(id) = source.source {
            sources.extend(id.to_le_bytes());
            sources.extend(entry.offset.to_le_bytes());
        }
        sources.extend(entry.size.to_le_bytes());
        sources.push(0);
        objects.push(hierarchy_object(
            version,
            100 + entry.id,
            HierarchyKind::Sound,
            HierarchyBody::Sound(SoundHierarchyObject {
                source,
                settings: opaque(minimal_parameter_node(version)),
            }),
        ));
    }
    let mut track = minimal_music_track(version);
    let start = usize::from(version.at_least(112));
    track.splice(start..start + 4, sources);
    objects.push(hierarchy_object(
        version,
        200,
        HierarchyKind::MusicTrack,
        HierarchyBody::MusicTrack(opaque(track)),
    ));
    bank.chunks.push(BankChunk::Hierarchy(objects));
    from_bytes(&to_bytes(&bank).unwrap()).unwrap()
}

#[test]
fn grow_and_shrink_keep_sound_and_track_lengths_and_legacy_offsets_synchronized() {
    for &number in SUPPORTED_VERSIONS {
        let version = BankVersion::new(number).unwrap();
        let mut bank = fixture(version);
        let original = to_bytes(&bank).unwrap();
        let before = BankLinks::new(&bank);
        let location = before.media[0].location;
        assert_eq!(before.sources.len(), 4);
        for looping in [true, false] {
            let payload = wem::pcm(looping);
            let pending = bank
                .prepare_wem_replacement(location, payload.clone(), 16)
                .unwrap();
            assert!(!pending.needs_review());
            assert_eq!(
                pending.affected_objects().count(),
                if version.before(113) { 3 } else { 2 }
            );
            assert_eq!(pending.changes().len(), 2);
            pending.commit();
            bank.validate().unwrap();
            let encoded = to_bytes(&bank).unwrap();
            bank = from_bytes(&encoded).unwrap();
            assert_eq!(bank.media_at(location).unwrap().data, payload);
            let links = BankLinks::new(&bank);
            let mut reader = SoundBankReader::new(std::io::Cursor::new(&encoded)).unwrap();
            assert_eq!(reader.read_links().unwrap(), links);
            assert_eq!(links.sources.len(), 4);
            for (i, source) in links.sources.iter().enumerate() {
                let entry = links.media[i % 2].entry;
                assert_eq!(source.resource_size, Some(entry.size), "version {number}");
                assert_eq!(
                    source.resource_offset,
                    version.before(113).then_some(entry.offset)
                );
                assert!(source.matches_entry(entry));
            }
        }
        assert_eq!(to_bytes(&bank).unwrap(), original);
    }
}
