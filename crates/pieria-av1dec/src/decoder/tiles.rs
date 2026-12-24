//! Where the symbols of a frame's tiles come from ([`TileSource`]), and how each tile's data
//! ended.

use pieria_headers::av1 as headers;

use crate::ec::{Reader, Symbols};

/// Where the symbols of a frame's tiles come from: the bytes of its temporal unit, or in
/// tests a writer that chooses them.
pub(crate) trait TileSource {
    /// What reads a tile's symbols.
    type Sym: Symbols;

    /// The symbols of tile `number`, `tile` saying where its bytes lie; `adapting` is whether
    /// its symbols adapt their CDFs.
    fn open(&mut self, number: usize, tile: &headers::Tile, adapting: bool) -> Self::Sym;

    /// Takes a decoded tile's symbols back, and says how its data ended.
    fn close(&mut self, number: usize, sym: Self::Sym) -> End;
}

/// How a tile's data ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// As the specification asks.
    Well,
    /// Within its bytes, but not with the padding the specification asks for: the tile is
    /// kept as decoded, and counted.
    Untidy,
    /// Past its bytes: the tile is damaged.
    Past,
}

/// The tiles of a temporal unit's bytes.
pub(crate) struct FromUnit<'a>(pub(crate) &'a [u8]);

impl<'a> TileSource for FromUnit<'a> {
    type Sym = Reader<'a>;

    fn open(&mut self, _number: usize, tile: &headers::Tile, adapting: bool) -> Reader<'a> {
        let data = self
            .0
            .get(tile.offset..tile.offset + tile.size)
            .unwrap_or_default();
        Reader::new(data, adapting)
    }

    fn close(&mut self, _number: usize, sym: Reader<'a>) -> End {
        if sym.ended_well() {
            End::Well
        } else if sym.ended_inside() {
            End::Untidy
        } else {
            End::Past
        }
    }
}
