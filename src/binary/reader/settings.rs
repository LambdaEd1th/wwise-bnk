//! Plug-ins, synchronization, environmental settings, references and platform.
use crate::binary::primitives::{CountWidth, SliceReader, ensure_empty, ensure_enumeration};
use crate::error::{BnkError, Result};
use crate::types::*;
use crate::version::BankVersion;
use crate::{DecodeOptions, EnumerationKind};

pub(super) fn parse_plugins(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<Vec<PluginReference>> {
    if version.before(118) {
        return Err(BnkError::invalid(
            "INIT",
            offset,
            format!("INIT is not defined for version {}", version.number()),
        ));
    }
    let mut reader = SliceReader::new(bytes, offset);
    let count = reader.count("INIT plugin count", CountWidth::U32, options.limits)?;
    let mut plugins = Vec::with_capacity(count);
    for _ in 0..count {
        let id = reader.u32("INIT plugin identifier")?;
        let library = if version.before(140) {
            reader.length_prefixed_string(
                CountWidth::U32,
                true,
                "INIT plugin library",
                options.limits,
            )?
        } else {
            reader.c_string("INIT plugin library", options.limits)?
        };
        plugins.push(PluginReference { id, library });
    }
    ensure_empty(&reader, "INIT")?;
    Ok(plugins)
}

pub(super) fn parse_game_synchronization(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<GameSynchronization> {
    let mut reader = SliceReader::new(bytes, offset);
    let voice_filter_behavior = if version.at_least(145) {
        let value_offset = reader.offset();
        let value = reader.u16("STMG voice filter behavior")?;
        if options.validation.is_strict() {
            ensure_enumeration(
                EnumerationKind::VoiceFilterBehavior,
                version,
                value.into(),
                "STMG voice filter behavior",
                value_offset,
            )?;
        }
        Some(VoiceFilterBehavior::from_raw(value))
    } else {
        None
    };
    let volume_threshold = reader.f32("STMG volume threshold")?;
    let maximum_voice_instances = reader.u16("STMG maximum voice instances")?;
    let compatibility_value = version
        .at_least(128)
        .then(|| reader.u16("STMG compatibility value"))
        .transpose()?;
    if options.validation.is_strict()
        && let Some(value) = compatibility_value
        && value != 50
    {
        return Err(BnkError::invalid(
            "STMG compatibility value",
            reader.offset().saturating_sub(2),
            format!("expected 50, found {value}"),
        ));
    }

    let state_count = reader.count("STMG state group count", CountWidth::U32, options.limits)?;
    let mut state_groups = Vec::with_capacity(state_count);
    for _ in 0..state_count {
        let id = reader.u32("STMG state group identifier")?;
        let default_transition_time = reader.u32("STMG default transition time")?;
        let transition_count = reader.count(
            "STMG custom transition count",
            CountWidth::U32,
            options.limits,
        )?;
        let mut custom_transitions = Vec::with_capacity(transition_count);
        for _ in 0..transition_count {
            custom_transitions.push(StateTransition {
                from: reader.u32("STMG transition source")?,
                to: reader.u32("STMG transition target")?,
                time: reader.u32("STMG transition time")?,
            });
        }
        state_groups.push(StateGroup {
            id,
            default_transition_time,
            custom_transitions,
        });
    }

    let switch_count = reader.count("STMG switch group count", CountWidth::U32, options.limits)?;
    let mut switch_groups = Vec::with_capacity(switch_count);
    for _ in 0..switch_count {
        let id = reader.u32("STMG switch group identifier")?;
        let parameter_id = reader.u32("STMG switch parameter identifier")?;
        let category = if version.at_least(112) {
            let value_offset = reader.offset();
            let value = reader.u8("STMG switch parameter category")?;
            if options.validation.is_strict() {
                ensure_enumeration(
                    EnumerationKind::ParameterCategory,
                    version,
                    value.into(),
                    "STMG switch parameter category",
                    value_offset,
                )?;
            }
            Some(ParameterCategory::from_raw(version, value))
        } else {
            None
        };
        let point_count =
            reader.count("STMG switch point count", CountWidth::U32, options.limits)?;
        let mut points = Vec::with_capacity(point_count);
        for _ in 0..point_count {
            let x = reader.f32("STMG switch point x")?;
            let y = reader.u32("STMG switch point y")?;
            let curve_offset = reader.offset();
            let curve = reader.u32("STMG switch point curve")?;
            if options.validation.is_strict() {
                ensure_enumeration(
                    EnumerationKind::FadeCurve,
                    version,
                    curve,
                    "STMG switch point curve",
                    curve_offset,
                )?;
            }
            points.push(IdentifierGraphPoint {
                x,
                y,
                curve: Curve(curve),
            });
        }
        switch_groups.push(SwitchGroup {
            id,
            parameter: ParameterReference {
                id: parameter_id,
                category,
            },
            points,
        });
    }

    let parameter_count =
        reader.count("STMG game parameter count", CountWidth::U32, options.limits)?;
    let mut game_parameters = Vec::with_capacity(parameter_count);
    for _ in 0..parameter_count {
        let id = reader.u32("STMG game parameter identifier")?;
        let default_value = reader.f32("STMG game parameter default")?;
        let interpolation = if version.at_least(112) {
            let mode_offset = reader.offset();
            let mode = reader.u32("STMG game parameter interpolation mode")?;
            if options.validation.is_strict() {
                ensure_enumeration(
                    EnumerationKind::GameParameterInterpolation,
                    version,
                    mode,
                    "STMG game parameter interpolation mode",
                    mode_offset,
                )?;
            }
            let attack = reader.f32("STMG game parameter interpolation attack")?;
            let release = reader.f32("STMG game parameter interpolation release")?;
            let binding_offset = reader.offset();
            let binding = reader.u8("STMG game parameter built-in binding")?;
            if options.validation.is_strict() {
                ensure_enumeration(
                    EnumerationKind::GameParameterBuiltIn,
                    version,
                    binding.into(),
                    "STMG game parameter built-in binding",
                    binding_offset,
                )?;
            }
            Some(GameParameterInterpolation {
                mode: InterpolationMode::from_raw(mode),
                attack,
                release,
                built_in_parameter: BuiltInParameter::from_raw(version, binding),
            })
        } else {
            None
        };
        game_parameters.push(GameParameter {
            id,
            default_value,
            interpolation,
        });
    }

    let mut u1 = Vec::new();
    if version.at_least(120) && version.before(125) {
        for context in ["STMG reserved u32 1", "STMG reserved u32 2"] {
            let value = reader.u32(context)?;
            if value != 0 {
                return Err(BnkError::invalid(
                    context,
                    reader.offset().saturating_sub(4),
                    format!("expected 0, found {value}"),
                ));
            }
        }
    } else if version.at_least(125) && version.before(140) {
        let value = reader.u32("STMG reserved u32")?;
        if value != 0 {
            return Err(BnkError::invalid(
                "STMG reserved u32",
                reader.offset().saturating_sub(4),
                format!("expected 0, found {value}"),
            ));
        }
    } else if version.at_least(140) {
        let count = reader.count("STMG u1 count", CountWidth::U32, options.limits)?;
        u1.reserve(count);
        for _ in 0..count {
            u1.push(GameSynchronizationU1 {
                identifier: reader.u32("STMG u1 identifier")?,
                u1: reader.f32("STMG u1 value 1")?,
                u2: reader.f32("STMG u1 value 2")?,
                u3: reader.f32("STMG u1 value 3")?,
                u4: reader.f32("STMG u1 value 4")?,
                u5: reader.f32("STMG u1 value 5")?,
                u6: reader.f32("STMG u1 value 6")?,
            });
        }
    }

    ensure_empty(&reader, "STMG")?;
    Ok(GameSynchronization {
        voice_filter_behavior,
        volume_threshold,
        maximum_voice_instances,
        compatibility_value,
        state_groups,
        switch_groups,
        game_parameters,
        u1,
    })
}

pub(super) fn parse_environments(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<EnvironmentSettings> {
    let mut reader = SliceReader::new(bytes, offset);
    let obstruction = parse_environment_bundle(&mut reader, version, options)?;
    let occlusion = parse_environment_bundle(&mut reader, version, options)?;
    ensure_empty(&reader, "ENVS")?;
    Ok(EnvironmentSettings {
        obstruction,
        occlusion,
    })
}

fn parse_environment_bundle(
    reader: &mut SliceReader<'_>,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<EnvironmentBundle> {
    Ok(EnvironmentBundle {
        volume: parse_environment_curve(reader, version, options)?,
        low_pass_filter: parse_environment_curve(reader, version, options)?,
        high_pass_filter: if version.at_least(112) {
            Some(parse_environment_curve(reader, version, options)?)
        } else {
            None
        },
    })
}

fn parse_environment_curve(
    reader: &mut SliceReader<'_>,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<EnvironmentCurve> {
    let enabled = match reader.u8("ENVS curve enabled")? {
        0 => false,
        1 => true,
        value => {
            return Err(BnkError::invalid(
                "ENVS curve enabled",
                reader.offset().saturating_sub(1),
                format!("expected 0 or 1, found {value}"),
            ));
        }
    };
    let mode_offset = reader.offset();
    let mode_raw = reader.u8("ENVS coordinate mode")?;
    if options.validation.is_strict() {
        ensure_enumeration(
            EnumerationKind::CoordinateMode,
            version,
            mode_raw.into(),
            "ENVS coordinate mode",
            mode_offset,
        )?;
    }
    let mode = CoordinateMode::from_raw(mode_raw);
    let count = reader.count("ENVS point count", CountWidth::U16, options.limits)?;
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        let x = reader.f32("ENVS point x")?;
        let y = reader.f32("ENVS point y")?;
        let curve_offset = reader.offset();
        let curve = reader.u32("ENVS point curve")?;
        if options.validation.is_strict() {
            ensure_enumeration(
                EnumerationKind::FadeCurve,
                version,
                curve,
                "ENVS point curve",
                curve_offset,
            )?;
        }
        points.push(GraphPoint {
            x,
            y,
            curve: Curve(curve),
        });
    }
    Ok(EnvironmentCurve {
        enabled,
        mode,
        points,
    })
}

pub(super) fn parse_references(
    bytes: &[u8],
    offset: usize,
    options: DecodeOptions,
) -> Result<BankReferences> {
    let mut reader = SliceReader::new(bytes, offset);
    let marker = reader.u32("STID marker")?;
    if options.validation.is_strict() && marker != 1 {
        return Err(BnkError::invalid(
            "STID marker",
            offset,
            format!("expected 1, found {marker}"),
        ));
    }
    let count = reader.count("STID reference count", CountWidth::U32, options.limits)?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        entries.push(BankReference {
            id: reader.u32("STID reference identifier")?,
            name: reader.length_prefixed_string(
                CountWidth::U8,
                false,
                "STID reference name",
                options.limits,
            )?,
        });
    }
    ensure_empty(&reader, "STID")?;
    Ok(BankReferences { marker, entries })
}

pub(super) fn parse_platform(
    bytes: &[u8],
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<PlatformSetting> {
    if version.before(113) {
        return Err(BnkError::invalid(
            "PLAT",
            offset,
            format!("PLAT is not defined for version {}", version.number()),
        ));
    }
    let mut reader = SliceReader::new(bytes, offset);
    let name = if version.before(118) {
        reader.length_prefixed_string(CountWidth::U32, false, "PLAT platform", options.limits)?
    } else if version.before(140) {
        reader.length_prefixed_string(CountWidth::U32, true, "PLAT platform", options.limits)?
    } else {
        reader.c_string("PLAT platform", options.limits)?
    };
    ensure_empty(&reader, "PLAT")?;
    Ok(PlatformSetting { name })
}
