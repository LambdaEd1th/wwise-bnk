use wwise_bnk::{
    BankChunk, BankHeader, BankVersion, EmbeddedMediaLocation, OwnedEmbeddedMedia, RawChunk,
    SoundBank, from_bytes, to_bytes,
};

#[test]
fn embedded_media_can_be_created_resolved_and_replaced() {
    let mut bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 1,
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
                data: vec![4, 5],
            },
        ],
        16,
    )
    .unwrap();

    let bytes = to_bytes(&bank).unwrap();
    let decoded = from_bytes(&bytes).unwrap();
    let media = decoded.embedded_media().unwrap();
    assert_eq!(media[0].id, 10);
    assert_eq!(media[0].data, [1, 2, 3]);
    assert_eq!(media[1].id, 20);
    assert_eq!(media[1].data, [4, 5]);
}

#[test]
fn one_located_media_can_be_replaced_without_touching_other_pairs_or_chunks() {
    let mut first = SoundBank {
        header: BankHeader {
            version: BankVersion::V112,
            id: 1,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: Vec::new(),
    };
    first
        .set_embedded_media(
            [
                OwnedEmbeddedMedia {
                    id: 10,
                    data: vec![1, 2, 3],
                },
                OwnedEmbeddedMedia {
                    id: 20,
                    data: vec![4, 5],
                },
            ],
            16,
        )
        .unwrap();

    let first_pair = first.chunks.clone();
    let mut bank = SoundBank {
        header: first.header,
        chunks: vec![
            first_pair[0].clone(),
            first_pair[1].clone(),
            BankChunk::Unknown(RawChunk {
                id: wwise_bnk::ChunkId(*b"TEST"),
                data: vec![9, 8, 7],
            }),
            first_pair[0].clone(),
            first_pair[1].clone(),
        ],
    };
    let untouched_pair = bank.chunks[0..2].to_vec();
    let unknown = bank.chunks[2].clone();

    bank.replace_embedded_media(
        EmbeddedMediaLocation {
            index_chunk: 3,
            data_chunk: 4,
            entry_index: 1,
        },
        vec![6, 7, 8, 9],
        16,
    )
    .unwrap();

    assert_eq!(bank.chunks[0..2], untouched_pair);
    assert_eq!(bank.chunks[2], unknown);
    let index = bank.build_index();
    let locations = index.embedded_media_locations(20);
    assert_eq!(locations.len(), 2);
    assert_eq!(
        index.embedded_media(&bank, 20).unwrap().unwrap().data,
        [4, 5]
    );
    let second = locations[1];
    let BankChunk::MediaIndex(entries) = &bank.chunks[second.index_chunk] else {
        panic!("expected DIDX")
    };
    let BankChunk::MediaData(data) = &bank.chunks[second.data_chunk] else {
        panic!("expected DATA")
    };
    let entry = entries[second.entry_index];
    assert_eq!(
        &data[entry.offset as usize..(entry.offset + entry.size) as usize],
        [6, 7, 8, 9]
    );
    assert!(from_bytes(&to_bytes(&bank).unwrap()).is_ok());
}

#[test]
fn reserved_media_entry_cannot_be_replaced_with_payload() {
    let mut bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V112,
            id: 1,
            language: 0,
            header_expand: Vec::new(),
        },
        chunks: Vec::new(),
    };
    bank.set_embedded_media(
        [OwnedEmbeddedMedia {
            id: 0,
            data: Vec::new(),
        }],
        16,
    )
    .unwrap();
    assert!(
        bank.replace_embedded_media(
            EmbeddedMediaLocation {
                index_chunk: 0,
                data_chunk: 1,
                entry_index: 0,
            },
            vec![1],
            16,
        )
        .is_err()
    );
}

#[test]
fn equal_size_edits_preserve_the_data_buffer_padding_and_trailing_bytes() {
    use wwise_bnk::MediaIndexEntry;
    let mut raw = vec![0xad; 52];
    raw[0..3].copy_from_slice(&[1, 2, 3]);
    let mut bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 1,
            language: 0,
            header_expand: vec![],
        },
        chunks: vec![
            BankChunk::MediaIndex(vec![
                MediaIndexEntry {
                    id: 1,
                    offset: 0,
                    size: 3,
                },
                MediaIndexEntry {
                    id: 2,
                    offset: 32,
                    size: 4,
                },
            ]),
            BankChunk::MediaData(raw.clone()),
        ],
    };
    let loc = bank.build_index().embedded_media_locations(1)[0];
    let ptr = bank.media_at(loc).unwrap().data.as_ptr();
    bank.replace_embedded_media(loc, vec![4, 5, 6], 16).unwrap();
    raw[0..3].copy_from_slice(&[4, 5, 6]);
    assert_eq!(bank.media_at(loc).unwrap().data.as_ptr(), ptr);
    assert_eq!(bank.chunks[1], BankChunk::MediaData(raw));
}

#[test]
fn aliased_entries_are_separated_and_bad_alignment_is_atomic() {
    use wwise_bnk::MediaIndexEntry;
    let mut bank = SoundBank {
        header: BankHeader {
            version: BankVersion::V140,
            id: 1,
            language: 0,
            header_expand: vec![],
        },
        chunks: vec![
            BankChunk::MediaIndex(vec![
                MediaIndexEntry {
                    id: 1,
                    offset: 0,
                    size: 3,
                },
                MediaIndexEntry {
                    id: 2,
                    offset: 0,
                    size: 4,
                },
                MediaIndexEntry {
                    id: 0,
                    offset: 1,
                    size: 0,
                },
            ]),
            BankChunk::MediaData(vec![1, 2, 3, 4]),
        ],
    };
    let loc = bank.build_index().embedded_media_locations(1)[0];
    let original = bank.clone();
    assert!(bank.replace_embedded_media(loc, vec![4, 5, 6], 3).is_err());
    assert_eq!(bank, original);
    bank.replace_embedded_media(loc, vec![4, 5, 6], 16).unwrap();
    let entries = bank.embedded_media().unwrap();
    assert_eq!(entries[0].data, [4, 5, 6]);
    assert_eq!(entries[1].data, [1, 2, 3, 4]);
    assert!(entries[2].data.is_empty());
    bank.validate().unwrap();
}
