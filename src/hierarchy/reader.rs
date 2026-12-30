//! Checked scalar input shared by editable decoding and validation.
use super::field::{HierarchyField, HierarchyFieldValue, HierarchyFields, validate_packed_value};
use crate::{
    BankVersion, BnkError, DecodeLimits, DecodeOptions, EnumerationKind, HierarchyFieldSemantic,
    PackedLayout, Result, ValidationMode,
};
use byteorder::{ByteOrder, LittleEndian};

/// Use the same layout checks and budgets without retaining editable fields
/// when checking an encoded field sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldOutput {
    Edit,
    Check,
}

pub(crate) struct FieldReader<'a> {
    output: FieldOutput,
    field_count: usize,
    bytes: &'a [u8],
    position: usize,
    base_offset: usize,
    fields: Vec<HierarchyField>,
    pub(super) validation: ValidationMode,
    limits: DecodeLimits,
    path_bytes: usize,
}

impl<'a> FieldReader<'a> {
    pub(crate) fn new(
        bytes: &'a [u8],
        base_offset: usize,
        options: DecodeOptions,
        output: FieldOutput,
    ) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
            fields: Vec::new(),
            output,
            field_count: 0,
            validation: options.validation,
            limits: options.limits,
            path_bytes: 0,
        }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    pub(crate) fn offset(&self) -> usize {
        self.base_offset + self.position
    }

    pub(crate) fn require(
        &self,
        condition: bool,
        context: &'static str,
        message: impl Into<String>,
    ) -> Result<()> {
        if self.validation.is_strict() && !condition {
            return Err(BnkError::invalid(context, self.offset(), message));
        }
        Ok(())
    }

    fn take(&mut self, length: usize, context: &'static str) -> Result<&'a [u8]> {
        if length > self.remaining() {
            return Err(BnkError::Truncated {
                context,
                offset: self.offset() as u64,
                needed: length,
                remaining: self.remaining(),
            });
        }
        let start = self.position;
        self.position += length;
        Ok(&self.bytes[start..self.position])
    }

    fn push(&mut self, path: impl Into<String>, value: HierarchyFieldValue) -> Result<()> {
        self.push_semantic(path, value, None)
    }

    fn push_semantic(
        &mut self,
        path: impl Into<String>,
        value: HierarchyFieldValue,
        semantic: Option<HierarchyFieldSemantic>,
    ) -> Result<()> {
        if self.field_count >= self.limits.max_hierarchy_fields {
            return Err(BnkError::LimitExceeded {
                resource: "HIRC fields",
                requested: self.field_count as u64 + 1,
                limit: self.limits.max_hierarchy_fields as u64,
            });
        }
        let path = path.into();
        let requested_path_bytes =
            self.path_bytes
                .checked_add(path.len())
                .ok_or(BnkError::IntegerOverflow {
                    context: "HIRC field path bytes",
                })?;
        if requested_path_bytes > self.limits.max_hierarchy_path_bytes {
            return Err(BnkError::LimitExceeded {
                resource: "HIRC field path bytes",
                requested: requested_path_bytes as u64,
                limit: self.limits.max_hierarchy_path_bytes as u64,
            });
        }
        self.path_bytes = requested_path_bytes;
        self.field_count += 1;
        if self.output == FieldOutput::Edit {
            self.fields.push(HierarchyField {
                path,
                value,
                semantic,
            });
        }
        Ok(())
    }

    pub(crate) fn u8(&mut self, path: impl Into<String>) -> Result<u8> {
        self.u8_semantic(path, None)
    }

    pub(crate) fn u8_semantic(
        &mut self,
        path: impl Into<String>,
        semantic: Option<HierarchyFieldSemantic>,
    ) -> Result<u8> {
        let path = path.into();
        let value = self.take(1, "HIRC u8")?[0];
        self.push_semantic(path, HierarchyFieldValue::U8(value), semantic)?;
        Ok(value)
    }

    pub(crate) fn packed_u8(
        &mut self,
        path: impl Into<String>,
        layout: PackedLayout,
    ) -> Result<u8> {
        let path = path.into();
        let offset = self.offset();
        let value = self.u8_semantic(
            path.clone(),
            Some(HierarchyFieldSemantic::Packed { layout }),
        )?;
        if self.validation.is_strict() {
            validate_packed_value(layout, value.into(), &path, offset)?;
        }
        Ok(value)
    }

    pub(crate) fn enum_u8(
        &mut self,
        path: impl Into<String>,
        enumeration: EnumerationKind,
        version: BankVersion,
    ) -> Result<u8> {
        let path = path.into();
        let offset = self.offset();
        let value = self.u8_semantic(
            path.clone(),
            Some(HierarchyFieldSemantic::Enumeration {
                enumeration,
                version: version.number(),
            }),
        )?;
        self.validate_enumeration(offset, &path, enumeration, version, value.into())?;
        Ok(value)
    }

    pub(crate) fn u16(&mut self, path: impl Into<String>) -> Result<u16> {
        self.u16_semantic(path, None)
    }

    pub(crate) fn i16(&mut self, path: impl Into<String>) -> Result<i16> {
        let path = path.into();
        let value = LittleEndian::read_i16(self.take(2, "HIRC i16")?);
        self.push(path, HierarchyFieldValue::I16(value))?;
        Ok(value)
    }

    fn u16_semantic(
        &mut self,
        path: impl Into<String>,
        semantic: Option<HierarchyFieldSemantic>,
    ) -> Result<u16> {
        let path = path.into();
        let value = LittleEndian::read_u16(self.take(2, "HIRC u16")?);
        self.push_semantic(path, HierarchyFieldValue::U16(value), semantic)?;
        Ok(value)
    }

    pub(crate) fn u32(&mut self, path: impl Into<String>) -> Result<u32> {
        self.u32_semantic(path, None)
    }

    fn u32_semantic(
        &mut self,
        path: impl Into<String>,
        semantic: Option<HierarchyFieldSemantic>,
    ) -> Result<u32> {
        let path = path.into();
        let value = LittleEndian::read_u32(self.take(4, "HIRC u32")?);
        self.push_semantic(path, HierarchyFieldValue::U32(value), semantic)?;
        Ok(value)
    }

    pub(crate) fn enum_u16(
        &mut self,
        path: impl Into<String>,
        enumeration: EnumerationKind,
        version: BankVersion,
    ) -> Result<u16> {
        let path = path.into();
        let offset = self.offset();
        let value = self.u16_semantic(
            path.clone(),
            Some(HierarchyFieldSemantic::Enumeration {
                enumeration,
                version: version.number(),
            }),
        )?;
        self.validate_enumeration(offset, &path, enumeration, version, value.into())?;
        Ok(value)
    }

    pub(crate) fn enum_u32(
        &mut self,
        path: impl Into<String>,
        enumeration: EnumerationKind,
        version: BankVersion,
    ) -> Result<u32> {
        let path = path.into();
        let offset = self.offset();
        let value = self.u32_semantic(
            path.clone(),
            Some(HierarchyFieldSemantic::Enumeration {
                enumeration,
                version: version.number(),
            }),
        )?;
        self.validate_enumeration(offset, &path, enumeration, version, value.into())?;
        Ok(value)
    }

    pub(crate) fn packed_u32(
        &mut self,
        path: impl Into<String>,
        layout: PackedLayout,
    ) -> Result<u32> {
        let path = path.into();
        let offset = self.offset();
        let value = self.u32_semantic(
            path.clone(),
            Some(HierarchyFieldSemantic::Packed { layout }),
        )?;
        if self.validation.is_strict() {
            validate_packed_value(layout, value.into(), &path, offset)?;
        }
        Ok(value)
    }

    pub(crate) fn constant_u8(&mut self, path: impl Into<String>, expected: u8) -> Result<u8> {
        let path = path.into();
        let offset = self.offset();
        let value = self.take(1, "HIRC constant u8")?[0];
        self.push_semantic(
            path,
            HierarchyFieldValue::U8(value),
            Some(HierarchyFieldSemantic::Constant {
                expected: expected.into(),
            }),
        )?;
        self.validate_constant(offset, value.into(), expected.into())?;
        Ok(value)
    }

    pub(crate) fn constant_u16(&mut self, path: impl Into<String>, expected: u16) -> Result<u16> {
        let path = path.into();
        let offset = self.offset();
        let value = LittleEndian::read_u16(self.take(2, "HIRC constant u16")?);
        self.push_semantic(
            path,
            HierarchyFieldValue::U16(value),
            Some(HierarchyFieldSemantic::Constant {
                expected: expected.into(),
            }),
        )?;
        self.validate_constant(offset, value.into(), expected.into())?;
        Ok(value)
    }

    pub(crate) fn constant_u32(&mut self, path: impl Into<String>, expected: u32) -> Result<u32> {
        let path = path.into();
        let offset = self.offset();
        let value = LittleEndian::read_u32(self.take(4, "HIRC constant u32")?);
        self.push_semantic(
            path,
            HierarchyFieldValue::U32(value),
            Some(HierarchyFieldSemantic::Constant {
                expected: expected.into(),
            }),
        )?;
        self.validate_constant(offset, value.into(), expected.into())?;
        Ok(value)
    }

    fn validate_constant(&self, offset: usize, actual: u64, expected: u64) -> Result<()> {
        if self.validation.is_strict() && actual != expected {
            return Err(BnkError::invalid(
                "HIRC fixed constant",
                offset,
                format!("expected {expected}, found {actual}"),
            ));
        }
        Ok(())
    }

    pub(super) fn validate_enumeration(
        &self,
        offset: usize,
        path: &str,
        enumeration: EnumerationKind,
        version: BankVersion,
        value: u64,
    ) -> Result<()> {
        let variants = enumeration.variants(version.number());
        if self.validation.is_strict()
            && !variants.is_empty()
            && !variants
                .iter()
                .any(|variant| u64::from(variant.value) == value)
        {
            return Err(BnkError::invalid(
                "HIRC enumeration",
                offset,
                format!("{path} has unknown {enumeration:?} value {value}"),
            ));
        }
        Ok(())
    }

    pub(crate) fn property_semantic(
        &mut self,
        path: impl Into<String>,
        semantic: Option<HierarchyFieldSemantic>,
    ) -> Result<u32> {
        let path = path.into();
        let value = LittleEndian::read_u32(self.take(4, "HIRC property value")?);
        self.push_semantic(path, HierarchyFieldValue::PropertyValue(value), semantic)?;
        Ok(value)
    }

    pub(crate) fn i32(&mut self, path: impl Into<String>) -> Result<i32> {
        let path = path.into();
        let value = LittleEndian::read_i32(self.take(4, "HIRC i32")?);
        self.push(path, HierarchyFieldValue::I32(value))?;
        Ok(value)
    }

    pub(crate) fn f32(&mut self, path: impl Into<String>) -> Result<f32> {
        let path = path.into();
        let value = f32::from_bits(LittleEndian::read_u32(self.take(4, "HIRC f32")?));
        self.push(path, HierarchyFieldValue::F32(value))?;
        Ok(value)
    }

    pub(crate) fn f64(&mut self, path: impl Into<String>) -> Result<f64> {
        let path = path.into();
        let value = f64::from_bits(LittleEndian::read_u64(self.take(8, "HIRC f64")?));
        self.push(path, HierarchyFieldValue::F64(value))?;
        Ok(value)
    }

    pub(crate) fn id(&mut self, path: impl Into<String>) -> Result<u32> {
        let path = path.into();
        let value = LittleEndian::read_u32(self.take(4, "HIRC identifier")?);
        self.push(path, HierarchyFieldValue::Identifier(value))?;
        Ok(value)
    }

    pub(crate) fn bytes(&mut self, path: impl Into<String>, length: usize) -> Result<()> {
        let bytes = self.take(length, "HIRC bytes")?;
        let value = if self.output == FieldOutput::Edit {
            bytes.to_vec()
        } else {
            Vec::new()
        };
        self.push(path, HierarchyFieldValue::Bytes(value))
    }

    pub(crate) fn finish(self) -> Result<HierarchyFields> {
        if self.position != self.bytes.len() {
            return Err(BnkError::invalid(
                "HIRC structured payload",
                self.offset(),
                format!("{} trailing bytes", self.remaining()),
            ));
        }
        Ok(HierarchyFields {
            fields: self.fields,
        })
    }
}
