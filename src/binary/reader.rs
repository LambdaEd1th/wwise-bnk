//! Top-level framing and owned chunk dispatch.
mod hierarchy;
mod settings;

use std::borrow::Cow;
use std::io::Read;

use super::primitives::{SliceReader, check_limit};
use crate::container::validate_twinning_chunks;
use crate::limits::DecodeOptions;
use crate::media::validate_media_pairs;
use hierarchy::parse_hierarchy;
pub(crate) use hierarchy::scan_sources;
use settings::{
    parse_environments, parse_game_synchronization, parse_platform, parse_plugins, parse_references,
};

use crate::error::{BnkError, Result};
use crate::types::*;
use crate::version::BankVersion;

pub fn from_bytes_with_options(bytes: &[u8], options: DecodeOptions) -> Result<SoundBank> {
    check_limit(
        "file bytes",
        bytes.len() as u64,
        options.limits.max_file_bytes,
    )?;
    let mut reader = SliceReader::new(bytes, 0);

    let magic = reader.four_cc("BKHD chunk identifier")?;
    if magic != ChunkId::BKHD.0 {
        return Err(BnkError::InvalidMagic {
            offset: 0,
            found: magic,
        });
    }
    let header_size = reader.u32("BKHD chunk size")? as usize;
    check_limit(
        "chunk bytes",
        header_size as u64,
        options.limits.max_chunk_bytes,
    )?;
    let header_offset = reader.offset();
    let header_bytes = reader.take(header_size, "BKHD chunk")?;
    let header = parse_header(header_bytes, header_offset)?;
    if options.validation.is_strict() {
        header.version.ensure_supported()?;
    }

    let mut chunks = Vec::new();
    while !reader.is_empty() {
        check_limit(
            "chunk count",
            (chunks.len() + 1) as u64,
            options.limits.max_chunks as u64,
        )?;
        let id = ChunkId(reader.four_cc("chunk identifier")?);
        let size = reader.u32("chunk size")? as usize;
        check_limit("chunk bytes", size as u64, options.limits.max_chunk_bytes)?;
        let offset = reader.offset();
        let data = reader.take(size, "chunk body")?;
        chunks.push(parse_chunk(
            id,
            Cow::Borrowed(data),
            offset,
            header.version,
            options,
        )?);
    }

    if options.validation.is_strict() {
        validate_media_pairs(&chunks)?;
    }
    if options.validation.is_twinning_compatible() {
        validate_twinning_chunks(header.version, &chunks)?;
    }
    Ok(SoundBank { header, chunks })
}

pub fn from_reader_with_options(
    mut reader: impl Read,
    options: DecodeOptions,
) -> Result<SoundBank> {
    let maximum =
        options
            .limits
            .max_file_bytes
            .checked_add(1)
            .ok_or(BnkError::IntegerOverflow {
                context: "reader limit",
            })?;
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(maximum)
        .read_to_end(&mut bytes)
        .map_err(|source| BnkError::io(bytes.len(), source))?;
    check_limit(
        "file bytes",
        bytes.len() as u64,
        options.limits.max_file_bytes,
    )?;
    from_bytes_with_options(&bytes, options)
}

pub(crate) fn parse_header(bytes: &[u8], offset: usize) -> Result<BankHeader> {
    let mut reader = SliceReader::new(bytes, offset);
    if bytes.len() < 12 {
        return Err(BnkError::Truncated {
            context: "BKHD fields",
            offset: offset as u64,
            needed: 12,
            remaining: bytes.len(),
        });
    }
    let version = BankVersion::new_unchecked(reader.u32("BKHD version")?);
    let id = reader.u32("BKHD bank identifier")?;
    let language = reader.u32("BKHD language")?;
    let header_expand = reader
        .take(reader.remaining(), "BKHD header expand")?
        .to_vec();
    Ok(BankHeader {
        version,
        id,
        language,
        header_expand,
    })
}

pub(crate) fn parse_chunk(
    id: ChunkId,
    bytes: Cow<'_, [u8]>,
    offset: usize,
    version: BankVersion,
    options: DecodeOptions,
) -> Result<BankChunk> {
    if !version.is_supported() && !matches!(id, ChunkId::DIDX | ChunkId::DATA) {
        return Ok(BankChunk::Unknown(RawChunk {
            id,
            data: bytes.into_owned(),
        }));
    }

    let parsed = match id {
        ChunkId::DIDX => parse_media_index(&bytes, offset, options).map(BankChunk::MediaIndex),
        ChunkId::DATA => return Ok(BankChunk::MediaData(bytes.into_owned())),
        ChunkId::INIT => parse_plugins(&bytes, offset, version, options).map(BankChunk::Plugins),
        ChunkId::STMG => parse_game_synchronization(&bytes, offset, version, options)
            .map(BankChunk::GameSynchronization),
        ChunkId::HIRC => {
            parse_hierarchy(&bytes, offset, version, options).map(BankChunk::Hierarchy)
        }
        ChunkId::STID => parse_references(&bytes, offset, options).map(BankChunk::References),
        ChunkId::ENVS => {
            parse_environments(&bytes, offset, version, options).map(BankChunk::Environments)
        }
        ChunkId::PLAT => parse_platform(&bytes, offset, version, options).map(BankChunk::Platform),
        _ => {
            return Ok(BankChunk::Unknown(RawChunk {
                id,
                data: bytes.into_owned(),
            }));
        }
    };

    match parsed {
        Ok(value) => Ok(value),
        Err(_) if options.validation.is_permissive() => Ok(BankChunk::Unknown(RawChunk {
            id,
            data: bytes.into_owned(),
        })),
        Err(error) => Err(error),
    }
}

pub(crate) fn parse_media_index(
    bytes: &[u8],
    offset: usize,
    options: DecodeOptions,
) -> Result<Vec<MediaIndexEntry>> {
    if !bytes.len().is_multiple_of(12) {
        return Err(BnkError::invalid(
            "DIDX",
            offset,
            format!("chunk length {} is not divisible by 12", bytes.len()),
        ));
    }
    let count = bytes.len() / 12;
    check_limit(
        "DIDX entries",
        count as u64,
        options.limits.max_entries as u64,
    )?;
    let mut reader = SliceReader::new(bytes, offset);
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(count)
        .map_err(|_| BnkError::LimitExceeded {
            resource: "DIDX allocation",
            requested: count as u64,
            limit: options.limits.max_entries as u64,
        })?;
    for _ in 0..count {
        entries.push(MediaIndexEntry {
            id: reader.u32("DIDX media identifier")?,
            offset: reader.u32("DIDX media offset")?,
            size: reader.u32("DIDX media size")?,
        });
    }
    Ok(entries)
}
