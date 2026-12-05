//! Reading Ogg files, written from RFC 3533: pages with their CRCs ([`parse_page`],
//! [`PageReader`]), packets put back together across pages for every logical stream
//! ([`Packets`], [`OggReader`]), grouped streams side by side and chained streams one after
//! another, the codec a stream carries ([`identify`]), and finding pages by granule position
//! ([`seek_granule`], [`last_granule`]), and where a chained link ends ([`link_end`]).
//!
//! Damaged data is stepped over: bytes that aren't a page whose CRC matches are skipped up to
//! the next one, and packets that lost a page are dropped, both counted. Packets are held within
//! `pieria_core`'s [`Limits`](pieria_core::Limits).

#![forbid(unsafe_code)]

mod codec;
mod packets;
mod page;
mod pages;
mod reader;
mod seek;
#[cfg(test)]
mod testing;

pub use codec::{OggCodec, flac_stream_start, identify};
pub use packets::{Packet, Packets};
pub use page::{CAPTURE, HEADER_LEN, MAX_PAGE_LEN, Page, page_len, parse_page, write_page};
pub use pages::PageReader;
pub use reader::OggReader;
pub use seek::{last_granule, link_end, seek_granule};
