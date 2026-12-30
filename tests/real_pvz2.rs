use std::fs;
use std::path::Path;
mod support;

use wwise_bnk::{
    BankChunk, BankVersion, HierarchyBody, HierarchyFields, HierarchyKind, SoundBank, from_bytes,
    to_bytes,
};

fn assert_structured(fields: &HierarchyFields, path: &Path, kind: HierarchyKind) {
    assert!(
        fields
            .fields
            .iter()
            .all(|field| field.path != "unparsed_version_payload"
                && field.path != "action_specific.unclassified"),
        "{} contains an unparsed {kind:?} payload",
        path.display()
    );
}

fn assert_bank_is_structured(bank: &SoundBank, path: &Path) -> usize {
    let mut hierarchy_objects = 0;
    for objects in bank.chunks.iter().filter_map(|chunk| match chunk {
        BankChunk::Hierarchy(objects) => Some(objects),
        _ => None,
    }) {
        hierarchy_objects += objects.len();
        for object in objects {
            match &object.body {
                HierarchyBody::EventAction(value) => {
                    assert_structured(&value.payload, path, object.kind)
                }
                HierarchyBody::DialogueEvent(value) => {
                    assert_structured(&value.association, path, object.kind)
                }
                HierarchyBody::Sound(value) => {
                    assert_structured(&value.settings, path, object.kind)
                }
                HierarchyBody::Effect(value)
                | HierarchyBody::Source(value)
                | HierarchyBody::AudioDevice(value) => {
                    assert_structured(&value.settings, path, object.kind)
                }
                HierarchyBody::AudioBus(value) | HierarchyBody::AuxiliaryAudioBus(value) => {
                    assert_structured(&value.settings, path, object.kind)
                }
                HierarchyBody::Attenuation(value)
                | HierarchyBody::LowFrequencyOscillatorModulator(value)
                | HierarchyBody::EnvelopeModulator(value)
                | HierarchyBody::TimeModulator(value)
                | HierarchyBody::SoundPlaylistContainer(value)
                | HierarchyBody::SoundSwitchContainer(value)
                | HierarchyBody::SoundBlendContainer(value)
                | HierarchyBody::ActorMixer(value)
                | HierarchyBody::MusicTrack(value)
                | HierarchyBody::MusicSegment(value)
                | HierarchyBody::MusicPlaylistContainer(value)
                | HierarchyBody::MusicSwitchContainer(value) => {
                    assert_structured(value, path, object.kind)
                }
                HierarchyBody::Raw(_) => assert_eq!(
                    object.kind,
                    HierarchyKind::Unknown,
                    "{} retains raw bytes for known {:?}",
                    path.display(),
                    object.kind
                ),
                HierarchyBody::StatefulPropertySetting(_) | HierarchyBody::Event(_) => {}
            }
        }
    }
    hierarchy_objects
}

fn validate_corpus(var: &str, version: BankVersion) -> (usize, usize) {
    let paths = support::fixtures(var, &["bnk"]);
    let mut hierarchy_objects = 0usize;
    for path in &paths {
        let bytes = fs::read(path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let bank = from_bytes(&bytes).unwrap_or_else(|error| {
            panic!("failed to decode {}: {error}", path.display());
        });
        assert_eq!(
            bank.version(),
            version,
            "unexpected version in {}",
            path.display()
        );
        hierarchy_objects += assert_bank_is_structured(&bank, path);
        let encoded = to_bytes(&bank).unwrap_or_else(|error| {
            panic!("failed to encode {}: {error}", path.display());
        });
        assert_eq!(
            encoded,
            bytes,
            "byte-exact round trip changed {}",
            path.display()
        );
    }
    (paths.len(), hierarchy_objects)
}

#[test]
#[ignore = "requires BNK_PVZ2_12_7_1"]
fn pvz2_12_7_1_banks_round_trip_byte_exactly() {
    assert_eq!(
        validate_corpus("BNK_PVZ2_12_7_1", BankVersion::V140),
        (399, 19_944)
    );
}

#[test]
#[ignore = "requires BNK_PVZ2_2014"]
fn pvz2_wwise_2014_banks_round_trip_byte_exactly() {
    assert_eq!(
        validate_corpus("BNK_PVZ2_2014", BankVersion::V112),
        (87, 6_462)
    );
}
