//! Optional private fixtures. No game files are needed by CI.
use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use bnk_archive::{
    AudioSourceType, SoundBankReader, from_bytes,
    media::{BankLinks, MediaCatalog, MediaInfo, WemInfo, matches_external_wem},
    to_bytes,
};

fn collect(root: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            collect(&entry.path(), files);
        } else if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("bnk") || e.eq_ignore_ascii_case("wem"))
        {
            files.push(entry.path());
        }
    }
}

#[test]
fn pvz2_media_and_remote_references_agree() {
    let Some(root) = std::env::var_os("BNK_PVZ2_12_7_1") else {
        return;
    };
    let mut files = Vec::new();
    collect(Path::new(&root), &mut files);
    let mut catalog = MediaCatalog::default();
    let mut counts = [0; 6];
    let mut partials = Vec::new();
    let mut streamed = HashMap::new();
    for (key, path) in files.iter().enumerate() {
        if catalog.add_external(key, &path.to_string_lossy()).is_some() {
            counts[0] += 1;
            continue;
        }
        let bytes = fs::read(path).unwrap();
        let bank = from_bytes(&bytes).unwrap();
        let links = BankLinks::new(&bank);
        assert_eq!(
            SoundBankReader::new(Cursor::new(&bytes))
                .unwrap()
                .read_links()
                .unwrap(),
            links
        );
        assert!(to_bytes(&bank).unwrap() == bytes);
        catalog.add_bank(key, &links);
        counts[1] += 1;
        for source in &links.sources {
            assert!(links.for_object(source.object).contains(source));
            if source.source_type == AudioSourceType::Streamed {
                *streamed.entry(source.media_id).or_insert(0) += 1;
                counts[2] += 1;
            }
        }
        for entry in links.media {
            let media = bank.media_at(entry.location).unwrap();
            match MediaInfo::inspect(media.data) {
                MediaInfo::Wem(wem) if wem.header.is_prefetch() => {
                    partials.push((key, media.id, media.data.to_vec()));
                    counts[3] += 1;
                }
                MediaInfo::Wem(wem) => {
                    assert!(wem.is_complete());
                    counts[4] += 1;
                }
                MediaInfo::Midi {
                    milli_bpm: Some(120_000),
                } => counts[5] += 1,
                other => panic!("unexpected media in {}: {other:?}", path.display()),
            }
        }
    }
    assert_eq!(counts, [731, 399, 437, 306, 4932, 2]);
    assert_eq!(streamed.len(), 368);
    for id in streamed.keys() {
        let &[file] = catalog.external(*id) else {
            panic!("missing or ambiguous WEM {id}")
        };
        let info = WemInfo::inspect(&fs::read(&files[file]).unwrap()).unwrap();
        assert!(info.is_complete());
        for (_, source) in catalog.references(*id) {
            assert_eq!(source.matches_codec(info.header.codec), Some(true));
        }
    }
    let mut cross = 0;
    for (key, id, data) in partials {
        let &[file] = catalog.external(id) else {
            panic!("missing or ambiguous prefix {id}")
        };
        assert!(matches_external_wem(
            &data,
            &fs::read(&files[file]).unwrap()
        ));
        let sources = catalog.references(id);
        assert!(!sources.is_empty());
        cross += usize::from(sources.iter().all(|(bank, _)| *bank != key));
    }
    assert_eq!(cross, 304);
}
