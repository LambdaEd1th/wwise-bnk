use std::collections::BTreeMap;
use std::fs;
mod support;

use wwise_bnk::{BankChunk, from_bytes, to_bytes};

/// Exhaustive local regression over every reference bank in the PvZ
/// workspace. It is ignored in normal CI because those source assets are not
/// distributed with the crate.
#[test]
#[ignore = "requires the local PvZ/Twinning reference corpus"]
fn every_workspace_bank_is_strict_and_byte_exact() {
    let paths = support::fixtures("BNK_WORKSPACE", &["bnk"]);
    let mut versions = BTreeMap::<u32, usize>::new();
    let mut hierarchy_objects = 0_usize;
    for path in &paths {
        let bytes = fs::read(path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });
        let bank = from_bytes(&bytes).unwrap_or_else(|error| {
            panic!("failed to decode {}: {error}", path.display());
        });
        *versions.entry(bank.header.version.number()).or_default() += 1;
        hierarchy_objects += bank
            .chunks
            .iter()
            .filter_map(|chunk| match chunk {
                BankChunk::Hierarchy(objects) => Some(objects.len()),
                _ => None,
            })
            .sum::<usize>();
        let encoded = to_bytes(&bank).unwrap_or_else(|error| {
            panic!("failed to encode {}: {error}", path.display());
        });
        assert_eq!(encoded, bytes, "{} was not byte-exact", path.display());
    }

    eprintln!(
        "validated {} BNKs, {hierarchy_objects} HIRC objects, versions {versions:?}",
        paths.len()
    );
}
