//! Common byte widths, checked cursor operations and scalar encoding.
use crate::{BankVersion, BnkError, DecodeLimits, EnumerationKind, Result};
use byteorder::{ByteOrder, LittleEndian, WriteBytesExt};

pub(super) struct SliceReader<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: usize,
}

impl<'a> SliceReader<'a> {
    pub(super) fn new(bytes: &'a [u8], base_offset: usize) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
        }
    }

    pub(super) fn offset(&self) -> usize {
        self.base_offset + self.position
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.position == self.bytes.len()
    }

    pub(super) fn take(&mut self, length: usize, context: &'static str) -> Result<&'a [u8]> {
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

    pub(super) fn u8(&mut self, context: &'static str) -> Result<u8> {
        Ok(self.take(1, context)?[0])
    }

    pub(super) fn u16(&mut self, context: &'static str) -> Result<u16> {
        Ok(LittleEndian::read_u16(self.take(2, context)?))
    }

    pub(super) fn u32(&mut self, context: &'static str) -> Result<u32> {
        Ok(LittleEndian::read_u32(self.take(4, context)?))
    }

    pub(super) fn f32(&mut self, context: &'static str) -> Result<f32> {
        Ok(f32::from_bits(self.u32(context)?))
    }

    pub(super) fn four_cc(&mut self, context: &'static str) -> Result<[u8; 4]> {
        let bytes = self.take(4, context)?;
        Ok(bytes.try_into().expect("four-byte slice"))
    }

    pub(super) fn count(
        &mut self,
        context: &'static str,
        width: CountWidth,
        limits: DecodeLimits,
    ) -> Result<usize> {
        let count = match width {
            CountWidth::U8 => self.u8(context)? as usize,
            CountWidth::U16 => self.u16(context)? as usize,
            CountWidth::U32 => self.u32(context)? as usize,
        };
        check_limit("entry count", count as u64, limits.max_entries as u64)?;
        Ok(count)
    }

    pub(super) fn length_prefixed_string(
        &mut self,
        width: CountWidth,
        nul_terminated: bool,
        context: &'static str,
        limits: DecodeLimits,
    ) -> Result<String> {
        let length = self.count(context, width, limits)?;
        check_limit(
            "string bytes",
            length as u64,
            limits.max_string_bytes as u64,
        )?;
        let bytes = self.take(length, context)?;
        let bytes = if nul_terminated {
            match bytes.split_last() {
                Some((&0, content)) => content,
                _ => {
                    return Err(BnkError::invalid(
                        context,
                        self.offset().saturating_sub(length),
                        "length-prefixed string is not NUL terminated",
                    ));
                }
            }
        } else {
            bytes
        };
        string_from_bytes(bytes, context, self.offset().saturating_sub(length))
    }

    pub(super) fn c_string(
        &mut self,
        context: &'static str,
        limits: DecodeLimits,
    ) -> Result<String> {
        let tail = &self.bytes[self.position..];
        let Some(length) = tail.iter().position(|byte| *byte == 0) else {
            return Err(BnkError::invalid(
                context,
                self.offset(),
                "missing NUL terminator",
            ));
        };
        check_limit(
            "string bytes",
            length as u64,
            limits.max_string_bytes as u64,
        )?;
        let bytes = self.take(length, context)?;
        let value = string_from_bytes(bytes, context, self.offset().saturating_sub(length))?;
        self.take(1, context)?;
        Ok(value)
    }
}

#[derive(Clone, Copy)]
pub(super) enum CountWidth {
    U8,
    U16,
    U32,
}

fn string_from_bytes(bytes: &[u8], context: &'static str, offset: usize) -> Result<String> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|error| BnkError::invalid(context, offset, format!("invalid UTF-8: {error}")))
}

pub(super) fn check_limit(resource: &'static str, requested: u64, limit: u64) -> Result<()> {
    if requested > limit {
        Err(BnkError::LimitExceeded {
            resource,
            requested,
            limit,
        })
    } else {
        Ok(())
    }
}

fn check_count_fit(count: usize, maximum: usize, context: &'static str) -> Result<()> {
    if count > maximum {
        Err(BnkError::LimitExceeded {
            resource: context,
            requested: count as u64,
            limit: maximum as u64,
        })
    } else {
        Ok(())
    }
}

pub(super) fn ensure_empty(reader: &SliceReader<'_>, context: &'static str) -> Result<()> {
    if reader.is_empty() {
        Ok(())
    } else {
        Err(BnkError::invalid(
            context,
            reader.offset(),
            format!("{} trailing bytes", reader.remaining()),
        ))
    }
}

pub(super) fn ensure_enumeration(
    enumeration: EnumerationKind,
    version: BankVersion,
    value: u32,
    context: &'static str,
    offset: usize,
) -> Result<()> {
    if enumeration.variant(version.number(), value).is_some() {
        Ok(())
    } else {
        Err(BnkError::invalid(
            context,
            offset,
            format!(
                "unknown {enumeration:?} value {value} for Wwise {}",
                version.number()
            ),
        ))
    }
}

pub(super) fn write_count(
    output: &mut Vec<u8>,
    count: usize,
    width: CountWidth,
    context: &'static str,
) -> Result<()> {
    match width {
        CountWidth::U8 => {
            check_count_fit(count, u8::MAX as usize, context)?;
            output.push(count as u8);
        }
        CountWidth::U16 => {
            check_count_fit(count, u16::MAX as usize, context)?;
            output
                .write_u16::<LittleEndian>(count as u16)
                .expect("Vec write");
        }
        CountWidth::U32 => {
            check_count_fit(count, u32::MAX as usize, context)?;
            output
                .write_u32::<LittleEndian>(count as u32)
                .expect("Vec write");
        }
    }
    Ok(())
}

pub(super) fn write_length_string(
    output: &mut Vec<u8>,
    value: &str,
    width: CountWidth,
    nul_terminated: bool,
    context: &'static str,
) -> Result<()> {
    if value.as_bytes().contains(&0) {
        return Err(BnkError::invalid(
            context,
            0,
            "embedded NUL byte is not representable",
        ));
    }
    let length = value
        .len()
        .checked_add(usize::from(nul_terminated))
        .ok_or(BnkError::IntegerOverflow { context })?;
    write_count(output, length, width, context)?;
    output.extend_from_slice(value.as_bytes());
    if nul_terminated {
        output.push(0);
    }
    Ok(())
}

pub(super) fn write_c_string(
    output: &mut Vec<u8>,
    value: &str,
    context: &'static str,
) -> Result<()> {
    if value.as_bytes().contains(&0) {
        return Err(BnkError::invalid(
            context,
            0,
            "embedded NUL byte is not representable",
        ));
    }
    output.extend_from_slice(value.as_bytes());
    output.push(0);
    Ok(())
}
