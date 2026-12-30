//! Ordered, editable HIRC fields and their wire values.

use std::collections::HashMap;

use byteorder::{LittleEndian, WriteBytesExt};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::error::{BnkError, Result};
use crate::semantics::{
    CommonPropertyDescriptor, CommonPropertyValue, CommonPropertyValueKind, HierarchyFieldSemantic,
    PackedLayout, common_property_descriptor,
};
use crate::version::BankVersion;

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HierarchyFields {
    pub fields: Vec<HierarchyField>,
}

impl HierarchyFields {
    pub fn field(&self, path: &str) -> Option<&HierarchyField> {
        self.fields.iter().find(|field| field.path == path)
    }

    pub fn field_mut(&mut self, path: &str) -> Option<&mut HierarchyField> {
        self.fields.iter_mut().find(|field| field.path == path)
    }

    pub fn get(&self, path: &str) -> Option<&HierarchyFieldValue> {
        self.field(path).map(|field| &field.value)
    }

    pub fn get_mut(&mut self, path: &str) -> Option<&mut HierarchyFieldValue> {
        self.field_mut(path).map(|field| &mut field.value)
    }

    /// Replace one value while preserving its wire type and semantic
    /// constraints. Use this in editors that should not be able to
    /// accidentally change the HIRC field sequence.
    pub fn replace_value(
        &mut self,
        path: &str,
        value: HierarchyFieldValue,
    ) -> Result<HierarchyFieldValue> {
        let field = self.field_mut(path).ok_or_else(|| {
            BnkError::invalid(
                "HIRC field path",
                0,
                format!("field {path:?} does not exist"),
            )
        })?;
        field.replace_value(value)
    }

    pub fn iter_prefix(&self, prefix: &str) -> impl Iterator<Item = &HierarchyField> {
        self.fields
            .iter()
            .filter(move |field| field.path.starts_with(prefix))
    }

    pub fn is_opaque(&self) -> bool {
        self.fields.len() == 1 && self.fields[0].path == "unparsed_version_payload"
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        self.write_to(&mut output)?;
        Ok(output)
    }

    pub(crate) fn write_to(&self, output: &mut Vec<u8>) -> Result<()> {
        for field in &self.fields {
            field.value.write_to(output)?;
        }
        Ok(())
    }

    /// Validate Twinning-defined fixed constants and reserved packed bits
    /// without changing the lossless encoding behavior.
    pub fn validate_semantics(&self) -> Result<()> {
        for field in &self.fields {
            field.validate_semantic()?;
        }
        Ok(())
    }

    pub fn from_opaque_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            fields: vec![HierarchyField {
                path: "unparsed_version_payload".to_owned(),
                value: HierarchyFieldValue::Bytes(bytes.into()),
                semantic: None,
            }],
        }
    }

    /// Build a temporary zero-copy path index for repeated editor lookups.
    pub fn build_index(&self) -> HierarchyFieldIndex<'_> {
        HierarchyFieldIndex::new(self)
    }
}

/// Borrowed lookup index for one immutable [`HierarchyFields`] value.
///
/// Duplicate paths are retained because permissive/future layouts may contain
/// data that cannot yet be assigned a unique semantic path.
#[derive(Debug, Clone)]
pub struct HierarchyFieldIndex<'a> {
    fields: &'a HierarchyFields,
    positions: HashMap<&'a str, Vec<usize>>,
}

impl<'a> HierarchyFieldIndex<'a> {
    pub fn new(fields: &'a HierarchyFields) -> Self {
        let mut positions = HashMap::with_capacity(fields.fields.len());
        for (index, field) in fields.fields.iter().enumerate() {
            positions
                .entry(field.path.as_str())
                .or_insert_with(Vec::new)
                .push(index);
        }
        Self { fields, positions }
    }

    pub fn positions(&self, path: &str) -> &[usize] {
        self.positions
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn first(&self, path: &str) -> Option<&'a HierarchyField> {
        self.fields.fields.get(*self.positions(path).first()?)
    }
}

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct HierarchyField {
    pub path: String,
    pub value: HierarchyFieldValue,
    /// Optional Twinning-derived interpretation. It does not participate in
    /// binary encoding, so unknown and future values remain lossless.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub semantic: Option<HierarchyFieldSemantic>,
}

impl HierarchyField {
    pub fn replace_value(&mut self, value: HierarchyFieldValue) -> Result<HierarchyFieldValue> {
        if std::mem::discriminant(&self.value) != std::mem::discriminant(&value)
            || self.value.wire_size() != value.wire_size()
        {
            return Err(BnkError::invalid(
                "HIRC field value",
                0,
                format!(
                    "{} requires wire type {} ({} bytes), found {} ({} bytes)",
                    self.path,
                    self.value.type_name(),
                    self.value.wire_size(),
                    value.type_name(),
                    value.wire_size()
                ),
            ));
        }
        let previous = std::mem::replace(&mut self.value, value);
        if let Err(error) = self.validate_semantic() {
            self.value = previous;
            return Err(error);
        }
        Ok(previous)
    }

    pub fn validate_semantic(&self) -> Result<()> {
        let Some(semantic) = self.semantic else {
            return Ok(());
        };
        let Some(raw) = self.value.unsigned_raw() else {
            return Ok(());
        };
        match semantic {
            HierarchyFieldSemantic::Constant { expected } if raw != expected => {
                Err(BnkError::invalid(
                    "HIRC fixed constant",
                    0,
                    format!("{} must be {expected}, found {raw}", self.path),
                ))
            }
            HierarchyFieldSemantic::MaskedConstant { mask, expected }
                if raw & mask != expected & mask =>
            {
                Err(BnkError::invalid(
                    "HIRC masked constant",
                    0,
                    format!(
                        "{} masked by 0x{mask:x} must be 0x{:x}, found 0x{:x}",
                        self.path,
                        expected & mask,
                        raw & mask
                    ),
                ))
            }
            HierarchyFieldSemantic::Packed { layout } => {
                validate_packed_value(layout, raw, &self.path, 0)
            }
            HierarchyFieldSemantic::Enumeration {
                enumeration,
                version,
            } => {
                let variants = enumeration.variants(version);
                if !variants.is_empty()
                    && !variants
                        .iter()
                        .any(|variant| u64::from(variant.value) == raw)
                {
                    return Err(BnkError::invalid(
                        "HIRC enumeration",
                        0,
                        format!("{} has unknown {enumeration:?} value {raw}", self.path),
                    ));
                }
                Ok(())
            }
            HierarchyFieldSemantic::CommonProperty {
                domain,
                version,
                property_id,
            } => {
                let Some(descriptor) = common_property_descriptor(version, domain, property_id)
                else {
                    return Ok(());
                };
                match descriptor.kind {
                    CommonPropertyValueKind::Boolean if raw > 1 => Err(BnkError::invalid(
                        "HIRC common property",
                        0,
                        format!("{} has non-boolean value {raw}", self.path),
                    )),
                    CommonPropertyValueKind::Enumerated => {
                        let Some(enumeration) = descriptor.enumeration else {
                            return Err(BnkError::invalid(
                                "HIRC common property",
                                0,
                                format!(
                                    "{} is enumerated but has no Twinning enumeration",
                                    self.path
                                ),
                            ));
                        };
                        if enumeration.variant(version, raw as u32).is_none() {
                            Err(BnkError::invalid(
                                "HIRC common property",
                                0,
                                format!("{} has unknown {enumeration:?} value {raw}", self.path),
                            ))
                        } else {
                            Ok(())
                        }
                    }
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    pub fn common_property_descriptor(&self) -> Option<CommonPropertyDescriptor> {
        let HierarchyFieldSemantic::CommonProperty {
            domain,
            version,
            property_id,
        } = self.semantic?
        else {
            return None;
        };
        common_property_descriptor(version, domain, property_id)
    }

    pub fn common_property_value(&self) -> Option<CommonPropertyValue> {
        let descriptor = self.common_property_descriptor()?;
        let raw = self.value.property_raw()?;
        Some(match descriptor.kind {
            CommonPropertyValueKind::Boolean => CommonPropertyValue::Boolean(raw != 0),
            CommonPropertyValueKind::Integer => CommonPropertyValue::Integer(raw as i32),
            CommonPropertyValueKind::Floater => CommonPropertyValue::Floater(f32::from_bits(raw)),
            CommonPropertyValueKind::Enumerated => CommonPropertyValue::Enumerated(raw),
            CommonPropertyValueKind::Identifier => CommonPropertyValue::Identifier(raw),
        })
    }

    pub fn common_property_enumeration_variant(
        &self,
    ) -> Option<crate::semantics::EnumerationVariant> {
        let descriptor = self.common_property_descriptor()?;
        let enumeration = descriptor.enumeration?;
        let raw = self.value.property_raw()?;
        let HierarchyFieldSemantic::CommonProperty { version, .. } = self.semantic? else {
            return None;
        };
        enumeration.variant(version, raw)
    }

    /// Set a common property only when the supplied value kind matches its
    /// version-resolved Twinning descriptor.
    pub fn set_common_property_value(&mut self, value: CommonPropertyValue) -> bool {
        let Some(descriptor) = self.common_property_descriptor() else {
            return false;
        };
        let HierarchyFieldSemantic::CommonProperty { version, .. } = self
            .semantic
            .expect("descriptor requires common-property semantic")
        else {
            unreachable!("descriptor requires common-property semantic");
        };
        let raw = match (descriptor.kind, value) {
            (CommonPropertyValueKind::Boolean, CommonPropertyValue::Boolean(value)) => {
                u32::from(value)
            }
            (CommonPropertyValueKind::Integer, CommonPropertyValue::Integer(value)) => value as u32,
            (CommonPropertyValueKind::Floater, CommonPropertyValue::Floater(value)) => {
                value.to_bits()
            }
            (CommonPropertyValueKind::Enumerated, CommonPropertyValue::Enumerated(value)) => {
                if descriptor
                    .enumeration
                    .is_none_or(|enumeration| enumeration.variant(version, value).is_none())
                {
                    return false;
                }
                value
            }
            (CommonPropertyValueKind::Identifier, CommonPropertyValue::Identifier(value)) => value,
            _ => return false,
        };
        match &mut self.value {
            HierarchyFieldValue::PropertyValue(current) => {
                *current = raw;
                true
            }
            _ => false,
        }
    }

    pub fn packed_member(&self, name: &str) -> Option<u64> {
        let HierarchyFieldSemantic::Packed { layout } = self.semantic? else {
            return None;
        };
        let member = layout.member(name)?;
        Some(member.get(self.value.unsigned_raw()?))
    }

    pub fn packed_member_enumeration_variant(
        &self,
        name: &str,
        version: BankVersion,
    ) -> Option<crate::semantics::EnumerationVariant> {
        let HierarchyFieldSemantic::Packed { layout } = self.semantic? else {
            return None;
        };
        let enumeration = layout.member_enumeration(name, version.number())?;
        let value = u32::try_from(self.packed_member(name)?).ok()?;
        enumeration.variant(version.number(), value)
    }

    /// Update one named packed member without affecting any other or reserved
    /// bits. Returns `false` if this field/layout/member does not match.
    pub fn set_packed_member(&mut self, name: &str, value: u64) -> bool {
        let Some(HierarchyFieldSemantic::Packed { layout }) = self.semantic else {
            return false;
        };
        let Some(member) = layout.member(name) else {
            return false;
        };
        if value >= (1_u64 << member.bit_width) {
            return false;
        }
        let Some(raw) = self.value.unsigned_raw() else {
            return false;
        };
        self.value.set_unsigned_raw(member.set(raw, value))
    }
}

#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    serde(tag = "type", content = "value", rename_all = "snake_case")
)]
pub enum HierarchyFieldValue {
    U8(u8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    F64(f64),
    Identifier(u32),
    /// Four-byte `AkPropValue` union. Use the accessors below according to
    /// the accompanying property identifier.
    PropertyValue(u32),
    #[cfg_attr(feature = "serde", serde(with = "serde_bytes"))]
    Bytes(Vec<u8>),
}

impl HierarchyFieldValue {
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::U8(_) => "u8",
            Self::U16(_) => "u16",
            Self::I16(_) => "i16",
            Self::U32(_) => "u32",
            Self::I32(_) => "i32",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
            Self::Identifier(_) => "identifier",
            Self::PropertyValue(_) => "property_value",
            Self::Bytes(_) => "bytes",
        }
    }

    pub fn wire_size(&self) -> usize {
        match self {
            Self::U8(_) => 1,
            Self::U16(_) | Self::I16(_) => 2,
            Self::U32(_)
            | Self::I32(_)
            | Self::F32(_)
            | Self::Identifier(_)
            | Self::PropertyValue(_) => 4,
            Self::F64(_) => 8,
            Self::Bytes(value) => value.len(),
        }
    }

    fn unsigned_raw(&self) -> Option<u64> {
        match self {
            Self::U8(value) => Some((*value).into()),
            Self::U16(value) => Some((*value).into()),
            Self::U32(value) | Self::Identifier(value) | Self::PropertyValue(value) => {
                Some((*value).into())
            }
            _ => None,
        }
    }

    fn set_unsigned_raw(&mut self, value: u64) -> bool {
        match self {
            Self::U8(raw) if u8::try_from(value).is_ok() => {
                *raw = value as u8;
                true
            }
            Self::U16(raw) if u16::try_from(value).is_ok() => {
                *raw = value as u16;
                true
            }
            Self::U32(raw) | Self::Identifier(raw) | Self::PropertyValue(raw)
                if u32::try_from(value).is_ok() =>
            {
                *raw = value as u32;
                true
            }
            _ => false,
        }
    }

    fn write_to(&self, output: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::U8(value) => output.push(*value),
            Self::U16(value) => output.write_u16::<LittleEndian>(*value).expect("Vec write"),
            Self::I16(value) => output.write_i16::<LittleEndian>(*value).expect("Vec write"),
            Self::U32(value) | Self::Identifier(value) | Self::PropertyValue(value) => {
                output.write_u32::<LittleEndian>(*value).expect("Vec write")
            }
            Self::I32(value) => output.write_i32::<LittleEndian>(*value).expect("Vec write"),
            Self::F32(value) => output
                .write_u32::<LittleEndian>(value.to_bits())
                .expect("Vec write"),
            Self::F64(value) => output
                .write_u64::<LittleEndian>(value.to_bits())
                .expect("Vec write"),
            Self::Bytes(value) => output.extend_from_slice(value),
        }
        Ok(())
    }
}

impl HierarchyFieldValue {
    pub fn property_as_f32(&self) -> Option<f32> {
        match self {
            Self::PropertyValue(value) => Some(f32::from_bits(*value)),
            _ => None,
        }
    }

    pub fn property_as_i32(&self) -> Option<i32> {
        match self {
            Self::PropertyValue(value) => Some(*value as i32),
            _ => None,
        }
    }

    pub fn property_as_bool(&self) -> Option<bool> {
        match self {
            Self::PropertyValue(0) => Some(false),
            Self::PropertyValue(1) => Some(true),
            _ => None,
        }
    }

    pub fn property_as_identifier(&self) -> Option<u32> {
        match self {
            Self::PropertyValue(value) => Some(*value),
            _ => None,
        }
    }

    pub fn property_raw(&self) -> Option<u32> {
        match self {
            Self::PropertyValue(value) => Some(*value),
            _ => None,
        }
    }

    pub fn set_property_f32(&mut self, value: f32) -> bool {
        match self {
            Self::PropertyValue(raw) => {
                *raw = value.to_bits();
                true
            }
            _ => false,
        }
    }

    pub fn set_property_i32(&mut self, value: i32) -> bool {
        match self {
            Self::PropertyValue(raw) => {
                *raw = value as u32;
                true
            }
            _ => false,
        }
    }

    pub fn set_property_identifier(&mut self, value: u32) -> bool {
        match self {
            Self::PropertyValue(raw) => {
                *raw = value;
                true
            }
            _ => false,
        }
    }
}

pub(super) fn validate_packed_value(
    layout: PackedLayout,
    raw: u64,
    path: &str,
    offset: usize,
) -> Result<()> {
    let invalid = raw & (!layout.used_mask() | layout.reserved_mask());
    if !layout.is_canonical(raw) {
        return Err(BnkError::invalid(
            "HIRC packed field",
            offset,
            format!("{path} has non-canonical value 0x{raw:02x} (reserved bits 0x{invalid:02x})"),
        ));
    }
    Ok(())
}

pub(super) fn indexed(prefix: &str, index: usize, field: &str) -> String {
    format!("{prefix}[{index}].{field}")
}
