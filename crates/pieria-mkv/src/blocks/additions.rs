//! The data a BlockGroup carries beside its block (RFC 9559's BlockAdditions), read within the
//! limits a file can't be trusted to keep to.

use pieria_core::{Error, Limits};

use super::BlockMore;
use crate::ebml::{as_u64, children, uint};
use crate::ids;

/// What one block addition is counted as besides its data, against the allocation limit: about
/// what holding it takes, so many tiny additions can't add up to far more than their bytes.
const ADDITION_COST: u64 = 32;

/// Adds the BlockMore elements of a BlockAdditions element's `body` to `out`, within `limits`:
/// as many as [`Limits::elements`] allows, and their data, each counted with
/// [`ADDITION_COST`] bytes more, within [`Limits::allocation`].
pub(super) fn read(
    out: &mut Vec<BlockMore>,
    body: &[u8],
    at: u64,
    limits: &Limits,
) -> Result<(), Error> {
    let mut cost = out
        .iter()
        .map(|m| as_u64(m.data.len()).saturating_add(ADDITION_COST))
        .sum::<u64>();
    for more in children(body, at) {
        let more = more?;
        if more.id != ids::BLOCK_MORE {
            continue;
        }
        limits.elements(as_u64(out.len()).saturating_add(1), more.at)?;
        let mut m = BlockMore {
            id: 1,
            data: Vec::new(),
        };
        for c in children(more.body, more.at) {
            let c = c?;
            match c.id {
                ids::BLOCK_ADD_ID => m.id = uint(c.body, c.at)?,
                ids::BLOCK_ADDITIONAL => m.data = c.body.to_vec(),
                _ => {}
            }
        }
        cost = cost.saturating_add(as_u64(m.data.len()).saturating_add(ADDITION_COST));
        limits.allocation(cost, more.at)?;
        out.push(m);
    }
    Ok(())
}
