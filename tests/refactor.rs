use std::io::Cursor;

use wwise_bnk::{
    BankChunk, BankHeader, BankVersion, ChunkId, DecodeLimits, DecodeOptions, HierarchyBody,
    HierarchyKind, OwnedEmbeddedMedia, RawChunk, SoundBank, SoundBankReader, ValidationMode,
    from_bytes_with_options, to_bytes, to_writer,
};

fn bank_with_media() -> SoundBank {
    let mut bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 7,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: Vec::new(),
    };
    bank.set_embedded_media(
        [
            OwnedEmbeddedMedia {
                id: 10,
                data: vec![1, 2, 3],
            },
            OwnedEmbeddedMedia {
                id: 20,
                data: vec![4, 5, 6, 7],
            },
        ],
        16,
    )
    .unwrap();
    bank
}

#[test]
fn streaming_writer_and_lazy_reader_preserve_the_owned_model() {
    let bank = bank_with_media();
    let expected = to_bytes(&bank).unwrap();
    let mut streamed = Vec::new();
    to_writer(&bank, &mut streamed).unwrap();
    assert_eq!(streamed, expected);

    let mut reader = SoundBankReader::new(Cursor::new(streamed)).unwrap();
    assert_eq!(reader.header(), &bank.header);
    assert_eq!(reader.chunk_locations().len(), 2);
    assert_eq!(
        reader.read_embedded_media(20).unwrap().unwrap(),
        [4, 5, 6, 7]
    );

    let mut copied = Vec::new();
    assert!(reader.copy_embedded_media(10, &mut copied).unwrap());
    assert_eq!(copied, [1, 2, 3]);
    assert!(!reader.copy_embedded_media(999, Vec::new()).unwrap());
    assert_eq!(reader.read_sound_bank().unwrap(), bank);
}

#[test]
fn rebuildable_indexes_resolve_chunks_hierarchy_and_media() {
    let mut bank = bank_with_media();
    bank.chunks
        .push(BankChunk::Hierarchy(vec![wwise_bnk::HierarchyObject {
            kind: HierarchyKind::Unknown,
            type_code: 255,
            id: 42,
            body: HierarchyBody::Raw(vec![9]),
        }]));
    let index = bank.build_index();
    assert_eq!(index.chunk_positions(ChunkId::DIDX), [0]);
    assert_eq!(index.hierarchy_object(&bank, 42).unwrap().id, 42);
    assert_eq!(
        index.embedded_media(&bank, 20).unwrap().unwrap().data,
        [4, 5, 6, 7]
    );
}

#[test]
fn twinning_compatible_mode_is_stricter_than_lossless_strict_mode() {
    let bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 7,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: vec![BankChunk::Unknown(RawChunk {
            id: ChunkId(*b"ABCD"),
            data: vec![1],
        })],
    };
    let bytes = to_bytes(&bank).unwrap();
    assert!(wwise_bnk::from_bytes(&bytes).is_ok());
    assert!(from_bytes_with_options(&bytes, DecodeOptions::twinning_compatible()).is_err());
    assert!(bank.validate().is_ok());
    assert!(bank.validate_twinning_compatibility().is_err());
    assert!(bank.validation_report().unwrap().twinning.is_err());
    let mut valid = bank_with_media();
    assert!(valid.validation_report().unwrap().twinning.is_ok());
    valid.chunks.pop();
    assert!(valid.validation_report().is_err());
}

#[test]
fn hirc_field_materialization_obeys_its_own_budget() {
    let mut dialogue = Vec::new();
    dialogue.extend_from_slice(&1_u32.to_le_bytes());
    dialogue.push(100);
    dialogue.extend_from_slice(&0_u32.to_le_bytes());
    dialogue.extend_from_slice(&0_u32.to_le_bytes());
    dialogue.push(0);
    dialogue.extend_from_slice(&0_u16.to_le_bytes());

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&1_u32.to_le_bytes());
    hirc.push(15);
    hirc.extend_from_slice(&(dialogue.len() as u32).to_le_bytes());
    hirc.extend_from_slice(&dialogue);

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"BKHD");
    bytes.extend_from_slice(&12_u32.to_le_bytes());
    bytes.extend_from_slice(&140_u32.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(b"HIRC");
    bytes.extend_from_slice(&(hirc.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&hirc);

    let options = DecodeOptions {
        limits: DecodeLimits {
            max_hierarchy_fields: 2,
            ..DecodeLimits::default()
        },
        validation: ValidationMode::Strict,
    };
    let error = from_bytes_with_options(&bytes, options).unwrap_err();
    assert!(error.to_string().contains("HIRC fields"));
}

#[test]
fn permissive_media_extraction_reports_the_undecodable_index() {
    let bytes = to_bytes(&bank_with_media()).unwrap();
    let mut options = DecodeOptions::permissive();
    options.limits.max_entries = 1;
    let mut reader = SoundBankReader::with_options(Cursor::new(&bytes), options).unwrap();
    assert!(matches!(
        reader.read_chunk(0).unwrap(),
        BankChunk::Unknown(_)
    ));
    assert!(reader.read_links().unwrap().media.is_empty());
    assert!(matches!(
        reader.read_embedded_media(10),
        Err(wwise_bnk::BnkError::LimitExceeded {
            requested: 2,
            limit: 1,
            ..
        })
    ));
    let mut output = Vec::new();
    assert!(reader.copy_embedded_media(20, &mut output).is_err());
    assert!(output.is_empty());
    assert_eq!(to_bytes(&reader.read_sound_bank().unwrap()).unwrap(), bytes);
}

#[test]
fn streaming_locations_distinguish_duplicate_ids_and_cache_both_tables() {
    #[derive(Default)]
    struct Counting {
        bytes: Cursor<Vec<u8>>,
        read: usize,
    }
    impl std::io::Read for Counting {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = self.bytes.read(buf)?;
            self.read += count;
            Ok(count)
        }
    }
    impl std::io::Seek for Counting {
        fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
            self.bytes.seek(pos)
        }
    }
    let mut bank = bank_with_media();
    bank.chunks.extend(bank.chunks.clone());
    let BankChunk::MediaIndex(entries) = &mut bank.chunks[2] else {
        unreachable!()
    };
    entries[1].id = 10;
    let bytes = to_bytes(&bank).unwrap();
    let mut reader = SoundBankReader::new(Counting {
        bytes: Cursor::new(bytes),
        read: 0,
    })
    .unwrap();
    let links = reader.read_links().unwrap();
    let location = links.media[3].location;
    assert_eq!(reader.read_embedded_media(10).unwrap().unwrap(), [1, 2, 3]);
    assert_eq!(
        reader.read_embedded_media_at(location).unwrap(),
        [4, 5, 6, 7]
    );
    let mut output = Vec::new();
    reader
        .copy_embedded_media_at(location, &mut output)
        .unwrap();
    assert_eq!(output, [4, 5, 6, 7]);
    assert!(reader.read_embedded_media(999).unwrap().is_none());
    let invalid = wwise_bnk::EmbeddedMediaLocation {
        data_chunk: 1,
        ..location
    };
    assert!(reader.read_embedded_media_at(invalid).is_err());
    // BKHD, four chunk headers, four index records and three payload reads.
    assert_eq!(reader.into_inner().read, 20 + 4 * 8 + 4 * 12 + 3 + 4 + 4);
}

#[test]
fn reserved_empty_entry_and_invalid_ranges_agree_across_readers() {
    let mut bank = bank_with_media();
    bank.set_embedded_media(
        [OwnedEmbeddedMedia {
            id: 0,
            data: vec![],
        }],
        16,
    )
    .unwrap();
    let loc = bank.build_index().embedded_media_locations(0)[0];
    let bytes = to_bytes(&bank).unwrap();
    let mut reader = SoundBankReader::new(Cursor::new(bytes)).unwrap();
    assert_eq!(
        reader.read_embedded_media_at(loc).unwrap(),
        Vec::<u8>::new()
    );
    assert!(bank.media_at(loc).unwrap().data.is_empty());
    assert!(reader.read_links().unwrap().media.is_empty());
    for id in [0, 1] {
        let BankChunk::MediaIndex(entries) = &mut bank.chunks[0] else {
            unreachable!()
        };
        entries[0].id = id;
        entries[0].size = 1;
        assert!(bank.media_at(loc).is_err());
        assert!(bank.embedded_media().is_err());
        assert!(bank.validate().is_err());
        assert!(wwise_bnk::media::BankLinks::new(&bank).media.is_empty());
    }
}
