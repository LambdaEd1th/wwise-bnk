//! Encode settings chunks with the same widths as the reader.
use crate::EnumerationKind;
use crate::binary::primitives::{
    CountWidth, ensure_enumeration, write_c_string, write_count, write_length_string,
};
use crate::error::{BnkError, Result};
use crate::types::*;
use crate::version::BankVersion;
use byteorder::{LittleEndian, WriteBytesExt};

pub(super) fn encode_plugins(plugins: &[PluginReference], version: BankVersion) -> Result<Vec<u8>> {
    if version.before(118) {
        return Err(BnkError::invalid(
            "INIT",
            0,
            format!("INIT is not defined for version {}", version.number()),
        ));
    }
    let mut output = Vec::new();
    write_count(&mut output, plugins.len(), CountWidth::U32, "INIT plugins")?;
    for plugin in plugins {
        output
            .write_u32::<LittleEndian>(plugin.id)
            .expect("Vec write");
        if version.before(140) {
            write_length_string(
                &mut output,
                &plugin.library,
                CountWidth::U32,
                true,
                "INIT plugin library",
            )?;
        } else {
            write_c_string(&mut output, &plugin.library, "INIT plugin library")?;
        }
    }
    Ok(output)
}

pub(super) fn encode_game_synchronization(
    value: &GameSynchronization,
    version: BankVersion,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    if version.at_least(145) {
        let behavior = value.voice_filter_behavior.ok_or_else(|| {
            BnkError::invalid(
                "STMG voice filter behavior",
                0,
                "field is required since version 145",
            )
        })?;
        ensure_enumeration(
            EnumerationKind::VoiceFilterBehavior,
            version,
            behavior.raw().into(),
            "STMG voice filter behavior",
            0,
        )?;
        output
            .write_u16::<LittleEndian>(behavior.raw())
            .expect("Vec write");
    } else if value.voice_filter_behavior.is_some() {
        return Err(BnkError::invalid(
            "STMG voice filter behavior",
            0,
            format!(
                "field is not present before Wwise 145, found it for {}",
                version.number()
            ),
        ));
    }
    output
        .write_u32::<LittleEndian>(value.volume_threshold.to_bits())
        .expect("Vec write");
    output
        .write_u16::<LittleEndian>(value.maximum_voice_instances)
        .expect("Vec write");
    if version.at_least(128) {
        let compatibility = value.compatibility_value.ok_or_else(|| {
            BnkError::invalid(
                "STMG compatibility value",
                0,
                "field is required since version 128",
            )
        })?;
        if compatibility != 50 {
            return Err(BnkError::invalid(
                "STMG compatibility value",
                0,
                format!("expected 50, found {compatibility}"),
            ));
        }
        output
            .write_u16::<LittleEndian>(compatibility)
            .expect("Vec write");
    } else if value.compatibility_value.is_some() {
        return Err(BnkError::invalid(
            "STMG compatibility value",
            0,
            format!(
                "field is not present before Wwise 128, found it for {}",
                version.number()
            ),
        ));
    }

    write_count(
        &mut output,
        value.state_groups.len(),
        CountWidth::U32,
        "STMG state groups",
    )?;
    for group in &value.state_groups {
        output
            .write_u32::<LittleEndian>(group.id)
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(group.default_transition_time)
            .expect("Vec write");
        write_count(
            &mut output,
            group.custom_transitions.len(),
            CountWidth::U32,
            "STMG transitions",
        )?;
        for transition in &group.custom_transitions {
            output
                .write_u32::<LittleEndian>(transition.from)
                .expect("Vec write");
            output
                .write_u32::<LittleEndian>(transition.to)
                .expect("Vec write");
            output
                .write_u32::<LittleEndian>(transition.time)
                .expect("Vec write");
        }
    }

    write_count(
        &mut output,
        value.switch_groups.len(),
        CountWidth::U32,
        "STMG switch groups",
    )?;
    for group in &value.switch_groups {
        output
            .write_u32::<LittleEndian>(group.id)
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(group.parameter.id)
            .expect("Vec write");
        if version.at_least(112) {
            let category = group.parameter.category.ok_or_else(|| {
                BnkError::invalid(
                    "STMG switch parameter category",
                    0,
                    "field is required since version 112",
                )
            })?;
            let category_raw = category.raw(version);
            ensure_enumeration(
                EnumerationKind::ParameterCategory,
                version,
                category_raw.into(),
                "STMG switch parameter category",
                0,
            )?;
            output.push(category_raw);
        } else if group.parameter.category.is_some() {
            return Err(BnkError::invalid(
                "STMG switch parameter category",
                0,
                format!(
                    "field is not present before Wwise 112, found it for {}",
                    version.number()
                ),
            ));
        }
        write_count(
            &mut output,
            group.points.len(),
            CountWidth::U32,
            "STMG switch points",
        )?;
        for point in &group.points {
            output
                .write_u32::<LittleEndian>(point.x.to_bits())
                .expect("Vec write");
            output
                .write_u32::<LittleEndian>(point.y)
                .expect("Vec write");
            ensure_enumeration(
                EnumerationKind::FadeCurve,
                version,
                point.curve.0,
                "STMG switch point curve",
                0,
            )?;
            output
                .write_u32::<LittleEndian>(point.curve.0)
                .expect("Vec write");
        }
    }

    write_count(
        &mut output,
        value.game_parameters.len(),
        CountWidth::U32,
        "STMG game parameters",
    )?;
    for parameter in &value.game_parameters {
        output
            .write_u32::<LittleEndian>(parameter.id)
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(parameter.default_value.to_bits())
            .expect("Vec write");
        if version.at_least(112) {
            let interpolation = parameter.interpolation.ok_or_else(|| {
                BnkError::invalid(
                    "STMG game parameter interpolation",
                    0,
                    "field is required since version 112",
                )
            })?;
            let mode = interpolation.mode.raw();
            ensure_enumeration(
                EnumerationKind::GameParameterInterpolation,
                version,
                mode,
                "STMG game parameter interpolation mode",
                0,
            )?;
            output.write_u32::<LittleEndian>(mode).expect("Vec write");
            output
                .write_u32::<LittleEndian>(interpolation.attack.to_bits())
                .expect("Vec write");
            output
                .write_u32::<LittleEndian>(interpolation.release.to_bits())
                .expect("Vec write");
            let binding = interpolation
                .built_in_parameter
                .raw(version)
                .ok_or_else(|| {
                    BnkError::invalid(
                        "STMG game parameter built-in binding",
                        0,
                        format!(
                            "{:?} is not available in version {}",
                            interpolation.built_in_parameter,
                            version.number()
                        ),
                    )
                })?;
            ensure_enumeration(
                EnumerationKind::GameParameterBuiltIn,
                version,
                binding.into(),
                "STMG game parameter built-in binding",
                0,
            )?;
            output.push(binding);
        } else if parameter.interpolation.is_some() {
            return Err(BnkError::invalid(
                "STMG game parameter interpolation",
                0,
                format!(
                    "field is not present before Wwise 112, found it for {}",
                    version.number()
                ),
            ));
        }
    }

    if version.before(140) && !value.u1.is_empty() {
        return Err(BnkError::invalid(
            "STMG u1",
            0,
            format!(
                "u1 records are only present since Wwise 140, found {} for {}",
                value.u1.len(),
                version.number()
            ),
        ));
    }
    if version.at_least(120) && version.before(125) {
        output.write_u32::<LittleEndian>(0).expect("Vec write");
        output.write_u32::<LittleEndian>(0).expect("Vec write");
    } else if version.at_least(125) && version.before(140) {
        output.write_u32::<LittleEndian>(0).expect("Vec write");
    } else if version.at_least(140) {
        write_count(&mut output, value.u1.len(), CountWidth::U32, "STMG u1")?;
        for item in &value.u1 {
            output
                .write_u32::<LittleEndian>(item.identifier)
                .expect("Vec write");
            for field in [item.u1, item.u2, item.u3, item.u4, item.u5, item.u6] {
                output
                    .write_u32::<LittleEndian>(field.to_bits())
                    .expect("Vec write");
            }
        }
    }
    Ok(output)
}

pub(super) fn encode_environments(
    value: &EnvironmentSettings,
    version: BankVersion,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    encode_environment_bundle(&mut output, &value.obstruction, version)?;
    encode_environment_bundle(&mut output, &value.occlusion, version)?;
    Ok(output)
}

fn encode_environment_bundle(
    output: &mut Vec<u8>,
    bundle: &EnvironmentBundle,
    version: BankVersion,
) -> Result<()> {
    encode_environment_curve(output, &bundle.volume, version)?;
    encode_environment_curve(output, &bundle.low_pass_filter, version)?;
    if version.at_least(112) {
        let high_pass = bundle.high_pass_filter.as_ref().ok_or_else(|| {
            BnkError::invalid(
                "ENVS high-pass filter",
                0,
                "field is required since version 112",
            )
        })?;
        encode_environment_curve(output, high_pass, version)?;
    } else if bundle.high_pass_filter.is_some() {
        return Err(BnkError::invalid(
            "ENVS high-pass filter",
            0,
            format!(
                "field is not present before Wwise 112, found it for {}",
                version.number()
            ),
        ));
    }
    Ok(())
}

fn encode_environment_curve(
    output: &mut Vec<u8>,
    value: &EnvironmentCurve,
    version: BankVersion,
) -> Result<()> {
    output.push(u8::from(value.enabled));
    let mode = value.mode.raw();
    ensure_enumeration(
        EnumerationKind::CoordinateMode,
        version,
        mode.into(),
        "ENVS coordinate mode",
        0,
    )?;
    output.push(mode);
    write_count(output, value.points.len(), CountWidth::U16, "ENVS points")?;
    for point in &value.points {
        output
            .write_u32::<LittleEndian>(point.x.to_bits())
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(point.y.to_bits())
            .expect("Vec write");
        ensure_enumeration(
            EnumerationKind::FadeCurve,
            version,
            point.curve.0,
            "ENVS point curve",
            0,
        )?;
        output
            .write_u32::<LittleEndian>(point.curve.0)
            .expect("Vec write");
    }
    Ok(())
}

pub(super) fn encode_references(value: &BankReferences) -> Result<Vec<u8>> {
    if value.marker != 1 {
        return Err(BnkError::invalid(
            "STID marker",
            0,
            format!("expected 1, found {}", value.marker),
        ));
    }
    let mut output = Vec::new();
    output
        .write_u32::<LittleEndian>(value.marker)
        .expect("Vec write");
    write_count(
        &mut output,
        value.entries.len(),
        CountWidth::U32,
        "STID references",
    )?;
    for entry in &value.entries {
        output
            .write_u32::<LittleEndian>(entry.id)
            .expect("Vec write");
        write_length_string(
            &mut output,
            &entry.name,
            CountWidth::U8,
            false,
            "STID reference name",
        )?;
    }
    Ok(output)
}

pub(super) fn encode_platform(value: &PlatformSetting, version: BankVersion) -> Result<Vec<u8>> {
    if version.before(113) {
        return Err(BnkError::invalid(
            "PLAT",
            0,
            format!("PLAT is not defined for version {}", version.number()),
        ));
    }
    let mut output = Vec::new();
    if version.before(118) {
        write_length_string(
            &mut output,
            &value.name,
            CountWidth::U32,
            false,
            "PLAT platform",
        )?;
    } else if version.before(140) {
        write_length_string(
            &mut output,
            &value.name,
            CountWidth::U32,
            true,
            "PLAT platform",
        )?;
    } else {
        write_c_string(&mut output, &value.name, "PLAT platform")?;
    }
    Ok(output)
}
