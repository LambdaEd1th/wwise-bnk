//! BNK container and chunk reader/writer.

mod primitives;
mod reader;
mod writer;

pub(crate) use reader::{
    from_bytes_with_options, from_reader_with_options, parse_chunk, parse_header,
    parse_media_index, scan_sources,
};
pub(crate) use writer::{to_bytes, to_writer};
