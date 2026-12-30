//! HIRC encoding and structural validation.
use crate::binary::primitives::{CountWidth, ensure_enumeration, write_count};
use crate::error::{BnkError, Result};
use crate::hierarchy::{
    FieldOutput, HierarchyFields, SourceLayout, decode_dialogue_fields, decode_event_action_fields,
    decode_fields,
};
use crate::types::*;
use crate::version::BankVersion;
use crate::{DecodeOptions, EnumerationKind, PackedLayout};
use byteorder::{LittleEndian, WriteBytesExt};

pub(super) fn encode_hierarchy(
    objects: &[HierarchyObject],
    version: BankVersion,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    write_count(&mut output, objects.len(), CountWidth::U32, "HIRC objects")?;
    for object in objects {
        let mapped_kind = HierarchyKind::from_code(version, object.type_code);
        if mapped_kind != object.kind {
            return Err(BnkError::invalid(
                "HIRC object type",
                0,
                format!(
                    "type code {} maps to {:?} in version {}, but object is {:?}",
                    object.type_code,
                    mapped_kind,
                    version.number(),
                    object.kind
                ),
            ));
        }
        match (&object.kind, &object.body) {
            (HierarchyKind::StatefulPropertySetting, HierarchyBody::StatefulPropertySetting(_))
            | (HierarchyKind::EventAction, HierarchyBody::EventAction(_))
            | (HierarchyKind::Event, HierarchyBody::Event(_))
            | (HierarchyKind::DialogueEvent, HierarchyBody::DialogueEvent(_))
            | (HierarchyKind::Sound, HierarchyBody::Sound(_))
            | (HierarchyKind::Effect, HierarchyBody::Effect(_))
            | (HierarchyKind::Source, HierarchyBody::Source(_))
            | (HierarchyKind::AudioDevice, HierarchyBody::AudioDevice(_))
            | (HierarchyKind::AudioBus, HierarchyBody::AudioBus(_))
            | (HierarchyKind::AuxiliaryAudioBus, HierarchyBody::AuxiliaryAudioBus(_))
            | (HierarchyKind::Attenuation, HierarchyBody::Attenuation(_))
            | (
                HierarchyKind::LowFrequencyOscillatorModulator,
                HierarchyBody::LowFrequencyOscillatorModulator(_),
            )
            | (HierarchyKind::EnvelopeModulator, HierarchyBody::EnvelopeModulator(_))
            | (HierarchyKind::TimeModulator, HierarchyBody::TimeModulator(_))
            | (HierarchyKind::SoundPlaylistContainer, HierarchyBody::SoundPlaylistContainer(_))
            | (HierarchyKind::SoundSwitchContainer, HierarchyBody::SoundSwitchContainer(_))
            | (HierarchyKind::SoundBlendContainer, HierarchyBody::SoundBlendContainer(_))
            | (HierarchyKind::ActorMixer, HierarchyBody::ActorMixer(_))
            | (HierarchyKind::MusicTrack, HierarchyBody::MusicTrack(_))
            | (HierarchyKind::MusicSegment, HierarchyBody::MusicSegment(_))
            | (HierarchyKind::MusicPlaylistContainer, HierarchyBody::MusicPlaylistContainer(_))
            | (HierarchyKind::MusicSwitchContainer, HierarchyBody::MusicSwitchContainer(_))
            | (_, HierarchyBody::Raw(_)) => {}
            (kind, body) => {
                return Err(BnkError::invalid(
                    "HIRC object body",
                    0,
                    format!("body {body:?} is incompatible with {kind:?}"),
                ));
            }
        }
        output.push(object.type_code);
        let length_at = output.len();
        output.extend_from_slice(&[0; 4]);
        output.extend_from_slice(&object.id.to_le_bytes());
        encode_hierarchy_body(&mut output, object.kind, &object.body, version)?;
        let length = output.len() - length_at - 4;
        let length = u32::try_from(length).map_err(|_| BnkError::LimitExceeded {
            resource: "HIRC object bytes",
            requested: length as u64,
            limit: u32::MAX as u64,
        })?;
        output[length_at..length_at + 4].copy_from_slice(&length.to_le_bytes());
    }
    Ok(output)
}

// Write each field sequence once. Re-read that exact span with the strict
// schema, without constructing a second editable object.
fn append_fields(
    output: &mut Vec<u8>,
    fields: &HierarchyFields,
    kind: HierarchyKind,
    version: BankVersion,
    action_type: Option<u8>,
) -> Result<()> {
    fields.validate_semantics()?;
    let start = output.len();
    fields.write_to(output)?;
    let bytes = &output[start..];
    let options = DecodeOptions::default();
    match action_type {
        Some(action) => {
            decode_event_action_fields(bytes, 0, version, action, options, FieldOutput::Check)?
        }
        None if kind == HierarchyKind::DialogueEvent => {
            decode_dialogue_fields(bytes, 0, version, options, FieldOutput::Check)?
        }
        None => decode_fields(kind, bytes, 0, version, options, FieldOutput::Check)?,
    };
    Ok(())
}

fn encode_hierarchy_body(
    output: &mut Vec<u8>,
    kind: HierarchyKind,
    body: &HierarchyBody,
    version: BankVersion,
) -> Result<()> {
    match body {
        HierarchyBody::StatefulPropertySetting(value) => {
            let width = if version.before(128) {
                CountWidth::U8
            } else {
                CountWidth::U16
            };
            write_count(
                output,
                value.values.len(),
                width,
                "stateful property values",
            )?;
            for item in &value.values {
                if version.before(128) {
                    output.push(u8::try_from(item.property_type).map_err(|_| {
                        BnkError::LimitExceeded {
                            resource: "stateful property type",
                            requested: item.property_type as u64,
                            limit: u8::MAX as u64,
                        }
                    })?);
                } else {
                    output
                        .write_u16::<LittleEndian>(item.property_type)
                        .expect("Vec write");
                }
            }
            for item in &value.values {
                output
                    .write_u32::<LittleEndian>(item.value.to_bits())
                    .expect("Vec write");
            }
            Ok(())
        }
        HierarchyBody::Event(value) => {
            let width = if version.before(125) {
                CountWidth::U32
            } else {
                CountWidth::U8
            };
            write_count(output, value.actions.len(), width, "event actions")?;
            for action in &value.actions {
                output
                    .write_u32::<LittleEndian>(*action)
                    .expect("Vec write");
            }
            Ok(())
        }
        HierarchyBody::EventAction(value) => {
            if EnumerationKind::EventActionType
                .variant(version.number(), value.action_type.into())
                .is_none()
            {
                return Err(BnkError::invalid(
                    "event action type",
                    0,
                    format!(
                        "unknown value {} for Wwise {}",
                        value.action_type,
                        version.number()
                    ),
                ));
            }
            let scope_layout = if version.before(125) {
                PackedLayout::EventActionScopeAndMode72
            } else {
                PackedLayout::EventActionScopeAndMode125
            };
            if !scope_layout.is_canonical(value.scope_and_mode.into()) {
                return Err(BnkError::invalid(
                    "event action scope and mode",
                    0,
                    format!("non-zero reserved bits in 0x{:02x}", value.scope_and_mode),
                ));
            }
            let mode = if version.before(125) {
                (value.scope_and_mode >> 1) & 0x07
            } else {
                (value.scope_and_mode >> 1) & 0x03
            };
            let valid_mode = if version.before(125) {
                matches!(mode, 0 | 1 | 2 | 4)
            } else {
                matches!(mode, 0..=2)
            };
            if !valid_mode {
                return Err(BnkError::invalid(
                    "event action mode",
                    0,
                    format!("unknown packed mode {mode}"),
                ));
            }
            output.push(value.scope_and_mode);
            output.push(value.action_type);
            output
                .write_u32::<LittleEndian>(value.target)
                .expect("Vec write");
            output.push(value.u1);
            append_fields(
                output,
                &value.payload,
                kind,
                version,
                Some(value.action_type),
            )
        }
        HierarchyBody::DialogueEvent(value) => {
            if version.at_least(88) {
                output.push(value.probability.ok_or_else(|| {
                    BnkError::invalid(
                        "dialogue event probability",
                        0,
                        "field is required since version 88",
                    )
                })?);
            } else if value.probability.is_some() {
                return Err(BnkError::invalid(
                    "dialogue event probability",
                    0,
                    "the probability is stored inside the association before Wwise 88",
                ));
            }
            append_fields(output, &value.association, kind, version, None)
        }
        HierarchyBody::Sound(value) => {
            encode_audio_source(output, &value.source, version)?;
            append_fields(output, &value.settings, kind, version, None)
        }
        HierarchyBody::Effect(value)
        | HierarchyBody::Source(value)
        | HierarchyBody::AudioDevice(value) => {
            output
                .write_u32::<LittleEndian>(value.plugin)
                .expect("Vec write");
            write_count(
                output,
                value.expand.len(),
                CountWidth::U32,
                "HIRC plug-in expand",
            )?;
            output.extend_from_slice(&value.expand);
            append_fields(output, &value.settings, kind, version, None)
        }
        HierarchyBody::AudioBus(value) | HierarchyBody::AuxiliaryAudioBus(value) => {
            output
                .write_u32::<LittleEndian>(value.parent)
                .expect("Vec write");
            if version.at_least(128) && value.parent == 0 {
                output
                    .write_u32::<LittleEndian>(value.audio_device.ok_or_else(|| {
                        BnkError::invalid(
                            "audio bus audio device",
                            0,
                            "root bus requires an audio-device identifier since version 128",
                        )
                    })?)
                    .expect("Vec write");
            } else if value.audio_device.is_some() {
                return Err(BnkError::invalid(
                    "audio bus audio device",
                    0,
                    format!(
                        "field is only present on root buses since Wwise 128, found it for parent {} in {}",
                        value.parent,
                        version.number()
                    ),
                ));
            }
            append_fields(output, &value.settings, kind, version, None)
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
            append_fields(output, value, kind, version, None)
        }
        HierarchyBody::Raw(bytes) => {
            output.extend_from_slice(bytes);
            Ok(())
        }
    }
}

fn encode_audio_source(
    output: &mut Vec<u8>,
    value: &AudioSourceSetting,
    version: BankVersion,
) -> Result<()> {
    let layout = SourceLayout::new(version, value.plugin, value.source_type);
    if !layout.flags.is_canonical(value.flags.into()) {
        return Err(BnkError::invalid(
            "audio source flags",
            0,
            format!("non-zero reserved bits in 0x{:02x}", value.flags),
        ));
    }
    if value.plugin_reserved.is_some_and(|reserved| reserved != 0) {
        return Err(BnkError::invalid(
            "audio source plug-in reserved value",
            0,
            "expected zero",
        ));
    }
    output
        .write_u32::<LittleEndian>(value.plugin)
        .expect("Vec write");
    let source_type = value.source_type.raw(version);
    ensure_enumeration(
        EnumerationKind::AudioSourceType,
        version,
        source_type,
        "audio source type",
        0,
    )?;
    if SourceLayout::wide_mode(version) {
        output
            .write_u32::<LittleEndian>(source_type)
            .expect("Vec write");
    } else {
        output.push(
            u8::try_from(source_type).map_err(|_| BnkError::LimitExceeded {
                resource: "audio source type",
                requested: source_type as u64,
                limit: u8::MAX as u64,
            })?,
        );
    }
    output
        .write_u32::<LittleEndian>(value.resource)
        .expect("Vec write");
    if layout.legacy_id {
        output
            .write_u32::<LittleEndian>(value.source.ok_or_else(|| {
                BnkError::invalid(
                    "audio source identifier",
                    0,
                    "field is required through version 112",
                )
            })?)
            .expect("Vec write");
        if layout.offset {
            output
                .write_u32::<LittleEndian>(value.resource_offset.ok_or_else(|| {
                    BnkError::invalid(
                        "audio source resource offset",
                        0,
                        "field is required for non-streamed sources through version 112",
                    )
                })?)
                .expect("Vec write");
        } else if value.resource_offset.is_some() {
            return Err(BnkError::invalid(
                "audio source resource offset",
                0,
                "streamed sources do not store an offset through version 112",
            ));
        }
    } else if value.source.is_some() || value.resource_offset.is_some() {
        return Err(BnkError::invalid(
            "audio source legacy fields",
            0,
            format!(
                "source identifier and resource offset are not present since Wwise 113, found one for {}",
                version.number()
            ),
        ));
    }
    if layout.size {
        output
            .write_u32::<LittleEndian>(value.resource_size.ok_or_else(|| {
                BnkError::invalid(
                    "audio source resource size",
                    0,
                    "field is required for this source type and bank version",
                )
            })?)
            .expect("Vec write");
    } else if value.resource_size.is_some() {
        return Err(BnkError::invalid(
            "audio source resource size",
            0,
            "legacy streamed sources do not store a resource size",
        ));
    }
    output.push(value.flags);
    if layout.plugin_reserved {
        output
            .write_u32::<LittleEndian>(value.plugin_reserved.ok_or_else(|| {
                BnkError::invalid(
                    "audio source plug-in reserved value",
                    0,
                    "field is required when the low plug-in identifier is at least two",
                )
            })?)
            .expect("Vec write");
    } else if value.plugin_reserved.is_some() {
        return Err(BnkError::invalid(
            "audio source plug-in reserved value",
            0,
            "field is not present when the low plug-in identifier is below two",
        ));
    }
    Ok(())
}
