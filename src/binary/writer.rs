//! Top-level encoding and chunk dispatch.
mod hierarchy;
mod settings;

use crate::media::validate_media_pairs;
use byteorder::{LittleEndian, WriteBytesExt};
use hierarchy::encode_hierarchy;
use settings::{
    encode_environments, encode_game_synchronization, encode_platform, encode_plugins,
    encode_references,
};
use std::borrow::Cow;
use std::io::Write;

use crate::error::{BnkError, Result};
use crate::types::*;
use crate::version::BankVersion;

pub fn to_writer(bank: &SoundBank, mut writer: impl Write) -> Result<()> {
    validate_media_pairs(&bank.chunks)?;
    let header = encode_header(&bank.header)?;
    write_chunk_to(&mut writer, ChunkId::BKHD, &header)?;
    for chunk in &bank.chunks {
        let data = encode_chunk(chunk, bank.header.version)?;
        write_chunk_to(&mut writer, chunk.id(), &data)?;
    }
    Ok(())
}

pub fn to_bytes(bank: &SoundBank) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    to_writer(bank, &mut output)?;
    Ok(output)
}

fn write_chunk_to(output: &mut impl Write, id: ChunkId, data: &[u8]) -> Result<()> {
    let length = u32::try_from(data.len()).map_err(|_| BnkError::LimitExceeded {
        resource: "chunk bytes",
        requested: data.len() as u64,
        limit: u32::MAX as u64,
    })?;
    output
        .write_all(&id.0)
        .map_err(|source| BnkError::io(0, source))?;
    output
        .write_u32::<LittleEndian>(length)
        .map_err(|source| BnkError::io(4, source))?;
    output
        .write_all(data)
        .map_err(|source| BnkError::io(8, source))?;
    Ok(())
}

fn encode_header(header: &BankHeader) -> Result<Vec<u8>> {
    let mut output = Vec::with_capacity(12 + header.header_expand.len());
    output
        .write_u32::<LittleEndian>(header.version.number())
        .expect("Vec write");
    output
        .write_u32::<LittleEndian>(header.id)
        .expect("Vec write");
    output
        .write_u32::<LittleEndian>(header.language)
        .expect("Vec write");
    output.extend_from_slice(&header.header_expand);
    Ok(output)
}

fn encode_chunk(chunk: &BankChunk, version: BankVersion) -> Result<Cow<'_, [u8]>> {
    let bytes = match chunk {
        BankChunk::MediaIndex(entries) => encode_media_index(entries),
        BankChunk::MediaData(data) => return Ok(Cow::Borrowed(data)),
        BankChunk::Plugins(plugins) => encode_plugins(plugins, version),
        BankChunk::GameSynchronization(value) => encode_game_synchronization(value, version),
        BankChunk::Hierarchy(objects) => encode_hierarchy(objects, version),
        BankChunk::References(references) => encode_references(references),
        BankChunk::Environments(settings) => encode_environments(settings, version),
        BankChunk::Platform(platform) => encode_platform(platform, version),
        BankChunk::Unknown(chunk) => return Ok(Cow::Borrowed(&chunk.data)),
    }?;
    Ok(Cow::Owned(bytes))
}

fn encode_media_index(entries: &[MediaIndexEntry]) -> Result<Vec<u8>> {
    let length = entries
        .len()
        .checked_mul(12)
        .ok_or(BnkError::IntegerOverflow {
            context: "DIDX length",
        })?;
    let mut output = Vec::with_capacity(length);
    for entry in entries {
        output
            .write_u32::<LittleEndian>(entry.id)
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(entry.offset)
            .expect("Vec write");
        output
            .write_u32::<LittleEndian>(entry.size)
            .expect("Vec write");
    }
    Ok(output)
}
