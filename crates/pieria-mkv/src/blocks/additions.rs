//! The data a BlockGroup carries beside its block (RFC 9559's BlockAdditions), read within the
//! limits a file can't be trusted to keep to, and only for the frames handed out.

use pieria_core::{Error, Limits, Source, read_exact_at};

use super::BlockMore;
use crate::ebml::{as_u64, children, uint};
use crate::ids;

/// What one block addition is counted as besides its data, against the allocation limit: about
/// what holding it takes, so many tiny additions can't add up to far more than their bytes.
const ADDITION_COST: u64 = 32;

/// The block additions whose data starts at byte `at` of `source` and takes `len` bytes, if a
/// block has them: as many as [`Limits::elements`] allows, and their data, each counted with
/// [`ADDITION_COST`] bytes more, within [`Limits::allocation`]. They aren't needed to read the
/// frames, so a malformed one, with a BlockAddID that isn't a number, a BlockAddID of 0, which
/// RFC 9559 rules out, or no BlockAdditional, is dropped, and one cut short ends the list.
pub(crate) fn read<S: Source + ?Sized>(
    source: &S,
    place: Option<(u64, u64)>,
    limits: &Limits,
) -> Result<Vec<BlockMore>, Error> {
    let Some((at, len)) = place else {
        return Ok(Vec::new());
    };
    let mut body = vec![0; limits.allocation(len, at)?];
    read_exact_at(source, at, &mut body)?;
    let mut out = Vec::new();
    let mut cost = 0u64;
    for more in children(&body, at) {
        let Ok(more) = more else {
            break;
        };
        if more.id != ids::BLOCK_MORE {
            continue;
        }
        let (mut id, mut data) = (Some(1), None);
        for c in children(more.body, more.at) {
            let Ok(c) = c else {
                id = None;
                break;
            };
            match c.id {
                ids::BLOCK_ADD_ID => id = uint(c.body, c.at).ok().filter(|&id| id != 0),
                ids::BLOCK_ADDITIONAL => data = Some(c.body),
                _ => {}
            }
        }
        let (Some(id), Some(data)) = (id, data) else {
            continue;
        };
        limits.elements(as_u64(out.len()).saturating_add(1), more.at)?;
        cost = cost.saturating_add(as_u64(data.len()).saturating_add(ADDITION_COST));
        limits.allocation(cost, more.at)?;
        out.push(BlockMore {
            id,
            data: data.to_vec(),
        });
    }
    Ok(out)
}
