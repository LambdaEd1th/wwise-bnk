//! Checked HIRC framing and decoding.
use crate::binary::primitives::{
    CountWidth, SliceReader, check_limit, ensure_empty, ensure_enumeration,
};
use crate::error::{BnkError, Result};
use crate::hierarchy::{
    FieldOutput, SourceLayout, decode_dialogue_fields, decode_event_action_fields, decode_fields,
};
use crate::types::*;
use crate::version::BankVersion;
use crate::{DecodeOptions, EnumerationKind, PackedLayout, ValidationMode};

struct Frame<'a> {
    index: usize,
    kind: HierarchyKind,
    type_code: u8,
    id: u32,
    body: &'a [u8],
    offset: usize,
}

fn visit_objects(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
    mut visit: impl FnMut(Frame<'_>) -> Result<()>,
) -> Result<()> {
    let mut reader = SliceReader::new(bytes, offset);
    let count = reader.count("HIRC object count", CountWidth::U32, options.limits)?;
    for index in 0..count {
        let type_code = reader.u8("HIRC object type")?;
        let length = reader.u32("HIRC object length")? as usize;
        if length < 4 {
            return Err(BnkError::invalid(
                "HIRC object length",
                reader.offset().saturating_sub(4),
                format!("length {length} is smaller than the four-byte identifier"),
            ));
        }
        check_limit(
            "HIRC object bytes",
            length as u64,
            options.limits.max_hierarchy_object_bytes as u64,
        )?;
        let object_offset = reader.offset();
        let object_bytes = reader.take(length, "HIRC object")?;
        let mut object_reader = SliceReader::new(object_bytes, object_offset);
        let id = object_reader.u32("HIRC object identifier")?;
        let body_bytes = object_reader.take(object_reader.remaining(), "HIRC object body")?;
        let kind = HierarchyKind::from_code(version, type_code);
        visit(Frame {
            index,
            kind,
            type_code,
            id,
            body: body_bytes,
            offset: object_offset + 4,
        })?;
    }
    ensure_empty(&reader, "HIRC")
}

pub(super) fn parse_hierarchy(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<Vec<HierarchyObject>> {
    let mut objects = Vec::new();
    visit_objects(bytes, offset, version, options, |frame| {
        let body = parse_hierarchy_body(frame.kind, frame.body, frame.offset, version, options)?;
        objects.push(HierarchyObject {
            kind: frame.kind,
            type_code: frame.type_code,
            id: frame.id,
            body,
        });
        Ok(())
    })?;
    Ok(objects)
}

/// Scan source prefixes without decoding clip settings, automation or
/// unrelated objects. Object framing and source budgets are always checked.
pub(crate) fn scan_sources(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
    mut emit: impl FnMut(usize, u32, HierarchyKind, usize, AudioSourceSetting),
) -> Result<()> {
    visit_objects(bytes, offset, version, options, |frame| {
        let mut reader = SliceReader::new(frame.body, frame.offset);
        let count = match frame.kind {
            HierarchyKind::Sound => 1,
            HierarchyKind::MusicTrack => {
                if version.at_least(112) {
                    let flags = reader.u8("music MIDI flags")?;
                    if options.validation.is_strict()
                        && !PackedLayout::MusicMidi.is_canonical(flags.into())
                    {
                        return Err(BnkError::invalid(
                            "music MIDI flags",
                            frame.offset,
                            "non-zero reserved bits",
                        ));
                    }
                }
                reader.count("music sources", CountWidth::U32, options.limits)?
            }
            _ => return Ok(()),
        };
        for index in 0..count {
            let source = parse_audio_source(&mut reader, version, options.validation)?;
            emit(frame.index, frame.id, frame.kind, index, source);
        }
        Ok(())
    })
}

fn parse_hierarchy_body(
    kind: HierarchyKind,
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<HierarchyBody> {
    match kind {
        HierarchyKind::StatefulPropertySetting => {
            let mut reader = SliceReader::new(bytes, offset);
            let count_width = if version.before(128) {
                CountWidth::U8
            } else {
                CountWidth::U16
            };
            let count =
                reader.count("stateful property value count", count_width, options.limits)?;
            let mut types = Vec::with_capacity(count);
            for _ in 0..count {
                types.push(if version.before(128) {
                    reader.u8("stateful property type")? as u16
                } else {
                    reader.u16("stateful property type")?
                });
            }
            let mut values = Vec::with_capacity(count);
            for property_type in types {
                values.push(StatefulPropertyValue {
                    property_type,
                    value: reader.f32("stateful property value")?,
                });
            }
            ensure_empty(&reader, "stateful property setting")?;
            Ok(HierarchyBody::StatefulPropertySetting(
                StatefulPropertySetting { values },
            ))
        }
        HierarchyKind::Event => {
            let mut reader = SliceReader::new(bytes, offset);
            let count_width = if version.before(125) {
                CountWidth::U32
            } else {
                CountWidth::U8
            };
            let count = reader.count("event action count", count_width, options.limits)?;
            let mut actions = Vec::with_capacity(count);
            for _ in 0..count {
                actions.push(reader.u32("event action identifier")?);
            }
            ensure_empty(&reader, "event")?;
            Ok(HierarchyBody::Event(Event { actions }))
        }
        HierarchyKind::EventAction => {
            let mut reader = SliceReader::new(bytes, offset);
            let scope_offset = reader.offset();
            let scope_and_mode = reader.u8("event action scope and mode")?;
            let scope_layout = if version.before(125) {
                PackedLayout::EventActionScopeAndMode72
            } else {
                PackedLayout::EventActionScopeAndMode125
            };
            if options.validation.is_strict() && !scope_layout.is_canonical(scope_and_mode.into()) {
                return Err(BnkError::invalid(
                    "event action scope and mode",
                    scope_offset,
                    format!("non-zero reserved bits in 0x{scope_and_mode:02x}"),
                ));
            }
            let mode = if version.before(125) {
                (scope_and_mode >> 1) & 0x07
            } else {
                (scope_and_mode >> 1) & 0x03
            };
            let valid_mode = if version.before(125) {
                matches!(mode, 0 | 1 | 2 | 4)
            } else {
                matches!(mode, 0..=2)
            };
            if options.validation.is_strict() && !valid_mode {
                return Err(BnkError::invalid(
                    "event action mode",
                    scope_offset,
                    format!("unknown packed mode {mode}"),
                ));
            }
            let action_type = reader.u8("event action type")?;
            if options.validation.is_strict()
                && EnumerationKind::EventActionType
                    .variant(version.number(), action_type.into())
                    .is_none()
            {
                return Err(BnkError::invalid(
                    "event action type",
                    reader.offset() - 1,
                    format!("unknown value {action_type} for Wwise {}", version.number()),
                ));
            }
            let target = reader.u32("event action target")?;
            let u1 = reader.u8("event action u1")?;
            let payload_offset = reader.offset();
            let payload_bytes = reader.take(reader.remaining(), "event action payload")?;
            let payload = decode_event_action_fields(
                payload_bytes,
                payload_offset,
                version,
                action_type,
                options,
                FieldOutput::Edit,
            )?;
            Ok(HierarchyBody::EventAction(EventAction {
                scope_and_mode,
                action_type,
                target,
                u1,
                payload,
            }))
        }
        HierarchyKind::DialogueEvent => {
            let mut reader = SliceReader::new(bytes, offset);
            let probability = version
                .at_least(88)
                .then(|| reader.u8("dialogue event probability"))
                .transpose()?;
            let association_offset = reader.offset();
            let association_bytes =
                reader.take(reader.remaining(), "dialogue event association")?;
            let association = decode_dialogue_fields(
                association_bytes,
                association_offset,
                version,
                options,
                FieldOutput::Edit,
            )?;
            Ok(HierarchyBody::DialogueEvent(DialogueEvent {
                probability,
                association,
            }))
        }
        HierarchyKind::Sound => {
            let mut reader = SliceReader::new(bytes, offset);
            let source = parse_audio_source(&mut reader, version, options.validation)?;
            let settings_offset = reader.offset();
            let settings_bytes = reader.take(reader.remaining(), "sound hierarchy settings")?;
            let settings = decode_fields(
                HierarchyKind::Sound,
                settings_bytes,
                settings_offset,
                version,
                options,
                FieldOutput::Edit,
            )?;
            Ok(HierarchyBody::Sound(SoundHierarchyObject {
                source,
                settings,
            }))
        }
        HierarchyKind::Effect | HierarchyKind::Source | HierarchyKind::AudioDevice => {
            let mut reader = SliceReader::new(bytes, offset);
            let plugin = reader.u32("HIRC plug-in identifier")?;
            let expand_length = reader.count(
                "HIRC plug-in expand length",
                CountWidth::U32,
                options.limits,
            )?;
            let expand = reader.take(expand_length, "HIRC plug-in expand")?.to_vec();
            let settings_offset = reader.offset();
            let settings_bytes = reader.take(reader.remaining(), "HIRC plug-in settings")?;
            let settings = decode_fields(
                kind,
                settings_bytes,
                settings_offset,
                version,
                options,
                FieldOutput::Edit,
            )?;
            let value = PluginHierarchyObject {
                plugin,
                expand,
                settings,
            };
            Ok(match kind {
                HierarchyKind::Effect => HierarchyBody::Effect(value),
                HierarchyKind::Source => HierarchyBody::Source(value),
                HierarchyKind::AudioDevice => HierarchyBody::AudioDevice(value),
                _ => unreachable!(),
            })
        }
        HierarchyKind::AudioBus | HierarchyKind::AuxiliaryAudioBus => {
            let mut reader = SliceReader::new(bytes, offset);
            let parent = reader.u32("audio bus parent")?;
            let audio_device = if version.at_least(128) && parent == 0 {
                Some(reader.u32("audio bus audio device")?)
            } else {
                None
            };
            let settings_offset = reader.offset();
            let settings_bytes = reader.take(reader.remaining(), "audio bus settings")?;
            let settings = decode_fields(
                kind,
                settings_bytes,
                settings_offset,
                version,
                options,
                FieldOutput::Edit,
            )?;
            let value = BusHierarchyObject {
                parent,
                audio_device,
                settings,
            };
            Ok(match kind {
                HierarchyKind::AudioBus => HierarchyBody::AudioBus(value),
                HierarchyKind::AuxiliaryAudioBus => HierarchyBody::AuxiliaryAudioBus(value),
                _ => unreachable!(),
            })
        }
        HierarchyKind::Attenuation
        | HierarchyKind::LowFrequencyOscillatorModulator
        | HierarchyKind::EnvelopeModulator
        | HierarchyKind::TimeModulator
        | HierarchyKind::SoundPlaylistContainer
        | HierarchyKind::SoundSwitchContainer
        | HierarchyKind::SoundBlendContainer
        | HierarchyKind::ActorMixer
        | HierarchyKind::MusicTrack
        | HierarchyKind::MusicSegment
        | HierarchyKind::MusicPlaylistContainer
        | HierarchyKind::MusicSwitchContainer => {
            let fields = decode_fields(kind, bytes, offset, version, options, FieldOutput::Edit)?;
            Ok(match kind {
                HierarchyKind::Attenuation => HierarchyBody::Attenuation(fields),
                HierarchyKind::LowFrequencyOscillatorModulator => {
                    HierarchyBody::LowFrequencyOscillatorModulator(fields)
                }
                HierarchyKind::EnvelopeModulator => HierarchyBody::EnvelopeModulator(fields),
                HierarchyKind::TimeModulator => HierarchyBody::TimeModulator(fields),
                HierarchyKind::SoundPlaylistContainer => {
                    HierarchyBody::SoundPlaylistContainer(fields)
                }
                HierarchyKind::SoundSwitchContainer => HierarchyBody::SoundSwitchContainer(fields),
                HierarchyKind::SoundBlendContainer => HierarchyBody::SoundBlendContainer(fields),
                HierarchyKind::ActorMixer => HierarchyBody::ActorMixer(fields),
                HierarchyKind::MusicTrack => HierarchyBody::MusicTrack(fields),
                HierarchyKind::MusicSegment => HierarchyBody::MusicSegment(fields),
                HierarchyKind::MusicPlaylistContainer => {
                    HierarchyBody::MusicPlaylistContainer(fields)
                }
                HierarchyKind::MusicSwitchContainer => HierarchyBody::MusicSwitchContainer(fields),
                _ => unreachable!(),
            })
        }
        _ => Ok(HierarchyBody::Raw(bytes.to_vec())),
    }
}

fn parse_audio_source(
    reader: &mut SliceReader<'_>,
    version: BankVersion,
    validation: ValidationMode,
) -> Result<AudioSourceSetting> {
    let plugin = reader.u32("audio source plug-in identifier")?;
    let source_type_offset = reader.offset();
    let source_type_raw = if SourceLayout::wide_mode(version) {
        reader.u32("audio source type")?
    } else {
        reader.u8("audio source type")? as u32
    };
    if validation.is_strict() {
        ensure_enumeration(
            EnumerationKind::AudioSourceType,
            version,
            source_type_raw,
            "audio source type",
            source_type_offset,
        )?;
    }
    let source_type = AudioSourceType::from_raw(version, source_type_raw);
    let layout = SourceLayout::new(version, plugin, source_type);
    let resource = reader.u32("audio source resource identifier")?;
    let source = layout
        .legacy_id
        .then(|| reader.u32("audio source identifier"))
        .transpose()?;
    let resource_offset = layout
        .offset
        .then(|| reader.u32("audio source resource offset"))
        .transpose()?;
    let resource_size = layout
        .size
        .then(|| reader.u32("audio source resource size"))
        .transpose()?;
    let flags_offset = reader.offset();
    let flags = reader.u8("audio source flags")?;
    if validation.is_strict() && !layout.flags.is_canonical(flags.into()) {
        return Err(BnkError::invalid(
            "audio source flags",
            flags_offset,
            format!("non-zero reserved bits in 0x{flags:02x}"),
        ));
    }
    let plugin_reserved = layout
        .plugin_reserved
        .then(|| reader.u32("audio source plug-in reserved value"))
        .transpose()?;
    if validation.is_strict() && plugin_reserved.is_some_and(|value| value != 0) {
        return Err(BnkError::invalid(
            "audio source plug-in reserved value",
            reader.offset().saturating_sub(4),
            format!("expected 0, found {}", plugin_reserved.unwrap_or_default()),
        ));
    }
    Ok(AudioSourceSetting {
        plugin,
        source_type,
        resource,
        source,
        resource_offset,
        resource_size,
        flags,
        plugin_reserved,
    })
}
