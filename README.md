# wwise-bnk

`wwise-bnk` is a pure Rust, version-aware reader and writer for Audiokinetic
Wwise `.bnk` sound banks.

The crate keeps chunk order and unknown data losslessly, decodes embedded WEM
media, exposes typed game-synchronization and environment settings, and
provides an editable field model for every hierarchy layout described by
Twinning across the supported Wwise generations.

## Installation

```toml
[dependencies]
wwise-bnk = { git = "https://github.com/LambdaEd1th/wwise-bnk" }
```

## Coverage

- Wwise bank versions 72, 88, 112, 113, 118, 120, 125, 128, 132, 134, 135,
  140, 145, and 150
- BKHD, DIDX/DATA, INIT, STMG, ENVS, HIRC, STID, and PLAT
- Complete Twinning-described HIRC field layouts for Wwise 72, 88, 112, 113,
  118, 120, 125, 128, 132, 134, 135, 140, 145, and 150: state, event/action,
  dialogue, sound, buses, effects, modulators, attenuation, actor/container,
  and music objects
- Typed, path-addressable RTPC, State, property, effect, metadata, positioning,
  auxiliary-send, playback, transition, association-path and music fields
- Exact STMG version boundaries: Wwise 120–124 and 125–139 fixed-zero tails,
  plus Twinning's neutral six-float `u1` records since Wwise 140
- Twinning-named, version-aware common-property and packed-field enumeration
  catalogs for editor UIs
- Byte-exact preservation of chunk order, unknown chunks, unknown hierarchy
  bodies, header expansion bytes, and DATA padding
- Configurable allocation limits and strict or permissive validation; writing
  structured HIRC data revalidates its counts, conditions, fixed constants,
  enumerations, and reserved packed bits
- Separate HIRC field-count and field-path allocation budgets for untrusted
  banks
- Seek-based lazy chunk access and streaming embedded-WEM extraction for large
  DATA chunks
- Streaming `to_writer` implementation that does not construct a second copy
  of the complete bank
- Rebuildable HIRC/WEM/chunk indexes for editor workloads
- Optional Serde support through the default `serde` feature

Plug-in-owned parameter blocks, unknown future hierarchy types, BKHD expansion
bytes, and Twinning's explicitly unknown fields intentionally remain lossless
byte or scalar boundaries: their schema is not selected by the BNK version and
must not be guessed by the archive layer.

## Editing hierarchy fields

```rust
use wwise_bnk::{BankChunk, HierarchyBody, HierarchyFieldValue, from_bytes, to_bytes};

let mut bank = from_bytes(&std::fs::read("Music.bnk")?)?;
for object in bank.chunks.iter_mut().filter_map(|chunk| match chunk {
    BankChunk::Hierarchy(objects) => Some(objects),
    _ => None,
}).flatten() {
    if let HierarchyBody::Sound(sound) = &mut object.body {
        if let Some(HierarchyFieldValue::PropertyValue(volume)) =
            sound.settings.get_mut("node.properties.regular[0].value_for_0")
        {
            *volume = 0.0_f32.to_bits();
        }
    }
}
std::fs::write("Music-edited.bnk", to_bytes(&bank)?)?;

# Ok::<(), Box<dyn std::error::Error>>(())
```

## Reading and writing

```rust
use wwise_bnk::{from_bytes, to_bytes};

let bytes = std::fs::read("Init.bnk")?;
let bank = from_bytes(&bytes)?;
assert_eq!(bank.version().number(), 140);
assert_eq!(to_bytes(&bank)?, bytes);

# Ok::<(), Box<dyn std::error::Error>>(())
```

Use `from_bytes_lossless` for an unknown version or a non-canonical known
chunk. Strict parsing is the default and rejects inconsistent lengths,
out-of-range media entries, invalid constants, and unsupported versions.
`DecodeOptions::twinning_compatible()` additionally enforces Twinning's exact
top-level chunk order. The default remains lossless and accepts unknown chunks.

Call `bank.validation_report()?` to perform structural validation once.
The returned `twinning` result describes any additional chunk-order or
version constraints. The individual validation methods remain available.

Disable serialization dependencies when only binary I/O is needed:

```toml
[dependencies]
wwise-bnk = {
    git = "https://github.com/LambdaEd1th/wwise-bnk",
    default-features = false,
}
```

## Large banks

`SoundBankReader` scans only the BKHD and chunk headers. It can decode selected
chunks or extract one WEM without loading the complete DATA chunk:

```rust
use std::fs::File;
use wwise_bnk::SoundBankReader;

let mut bank = SoundBankReader::new(File::open("Music.bnk")?)?;
let mut wem = File::create("123.wem")?;
bank.copy_embedded_media(123, &mut wem)?;

# Ok::<(), Box<dyn std::error::Error>>(())
```

The reader caches DIDX tables and builds the first-ID lookup on demand.
Keep its input unchanged while the reader is in use. For duplicate IDs, use
`read_embedded_media_at` or `copy_embedded_media_at` with a location from
`read_links()`. Permissive link scans omit unreadable indexes, but explicit
extraction reports the parse error and leaves the original chunk available.

## Embedded WEM media

```rust
use wwise_bnk::from_bytes;

let bytes = std::fs::read("Music.bnk")?;
let bank = from_bytes(&bytes)?;
for media in bank.embedded_media()? {
    std::fs::write(format!("{}.wem", media.id), media.data)?;
}

# Ok::<(), Box<dyn std::error::Error>>(())
```

Call `SoundBank::build_index()` when an editor repeatedly resolves HIRC or WEM
identifiers. Rebuild the index after mutating the bank.

For a complete WEM, prepare the edit before changing the document. Inspect
`changes()`, `affected_objects()`, and `needs_review()` against any other
open banks. Dropping the edit cancels it. Committing updates unambiguous
Sound and MusicTrack references, including moved offsets through version
112. Known codec conflicts and ambiguous reference rewrites return errors.

```rust
use wwise_bnk::{EmbeddedMediaLocation, from_bytes, to_bytes};

let mut bank = from_bytes(&std::fs::read("Music.bnk")?)?;
let edit = bank.prepare_wem_replacement(
    EmbeddedMediaLocation {
        index_chunk: 0,
        data_chunk: 1,
        entry_index: 3,
    },
    std::fs::read("replacement.wem")?,
    16,
)?;
edit.commit();
std::fs::write("Music-edited.bnk", to_bytes(&bank)?)?;

# Ok::<(), Box<dyn std::error::Error>>(())
```

Use the lower-level `replace_embedded_media` to change only the specified
DIDX/DATA pair and leave HIRC untouched. Both APIs preserve padding for
disjoint equal-size edits with compatible alignment. Other edits repack
the selected pair once, borrowing all unchanged payloads. Alignment 16
matches Twinning's SoundBank encoder.

## Linked audio and prefetch safety

Use `MediaInfo::inspect` on an exact DIDX slice to classify WEM, Wwise
MIDI, ADM3, FX, empty and unknown entries. Inspection uses the container
reader from `wwise-wem` with codec features disabled. `media::WemInfo`
re-exports the same metadata type. `info.header.sample_rate` retains the
source clock. Use `info.sample_rate()` for `samples` and `loop_range`,
including Switch Opus at 48 kHz. The duration describes the full stream
when known, including supported AAC edits. Check `info.is_complete()`
and `info.header.data_size` separately. A short stream may be a prefetch
or a truncated file. A matching filename alone cannot establish which.

```rust
use wwise_bnk::{SoundBank, media::{BankLinks, MediaCatalog, matches_external_wem}};

fn check(bank: &SoundBank, id: u32, path: &str, external: &[u8]) -> wwise_bnk::Result<bool> {
    let mut catalog = MediaCatalog::default();
    catalog.add_bank(0, &BankLinks::new(bank));
    catalog.add_external(1, path);
    for (_, item) in catalog.media(id) {
        let prefix = bank.media_at(item.location)?.data;
        if catalog.external(id) == [1] && matches_external_wem(prefix, external) {
            return Ok(true);
        }
    }
    Ok(false)
}
```

Add banks from one project to the same catalog with distinct keys. Use
`SoundBankReader::scan_links()` for unopened banks. It reads the DIDX
tables and HIRC source prefixes, skips DATA and unrelated settings, and
returns candidate locations. Use `read_links()` when full HIRC validation
is required. Recheck candidate locations against the opened document.
The catalog retains every occurrence and direct Sound and MusicTrack
reference, including source offsets through Wwise 112.
For purely streamed sources, require an unambiguous ID and check the codec
against the source plug-in. Rebuild after edits.

`replace_embedded_media` refuses to overwrite prefetch entries or replace
a WEM with an incomplete file. Extracting a fragment always preserves the
original bytes. No operation automatically edits an external file.

## Local reference tests

The normal test suite uses synthetic data. Opt into the private fixture
suites with a directory containing the matching unpacked resources.

```sh
export BNK_PVZ2_12_7_1=/path/to/12.7.1_unpacked
cargo test --test real_pvz2 pvz2_12_7_1 -- --ignored
cargo test --test media_corpus -- --ignored
BNK_PVZ2_2014=/path/to/2014 cargo test --test real_pvz2 wwise_2014 -- --ignored
BNK_WORKSPACE=/path/to/banks cargo test --test workspace_corpus -- --ignored
```

Missing directories and empty runs fail explicitly when requested.

## License

AGPL-3.0-or-later. See [LICENSE](LICENSE).
