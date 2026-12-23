//! One private read cache for the video and audio passes of a single request. No
//! source identifiers, cross-process reuse, persistent files or extra host budget.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::remux::segment::{Request, copy};

const PAGE: usize = 64 * 1024;
const PAGES: usize = 32 * 1024 * 1024 / PAGE;

pub(super) fn run(
    input: impl Read + Send,
    output: impl Write + Send,
    request: Request,
) -> Result<(), Failure> {
    // Unlocked host handles can be shared with the decoder. Keep the lock
    // over each request and reply pair so reads can never interleave.
    let ranges = Ranges::new(input, output)?;
    let source = Segment {
        size: ranges.size,
        state: Mutex::new((ranges, request.aac.is_some().then(BTreeMap::new))),
    };
    let result = copy(&source, request, &Limits::default());
    let (ranges, _) = source.state.into_inner().map_err(|_| read_failure())?;
    ranges.send(result, |out, bytes| out.write_all(&bytes))
}

type Pages = BTreeMap<u64, Vec<u8>>;

struct Segment<R, W> {
    size: u64,
    state: Mutex<(Ranges<R, W>, Option<Pages>)>,
}

impl<R: Read, W: Write> Source for Segment<R, W> {
    fn size(&self) -> Option<u64> {
        Some(self.size)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let mut state = self.state.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        let (ranges, pages) = &mut *state;
        let Some(pages) = pages else {
            return ranges.read_at(offset, buf);
        };
        let base = offset / PAGE as u64 * PAGE as u64;
        if pages.len() >= PAGES && !pages.contains_key(&base) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let page = match pages.entry(base) {
            std::collections::btree_map::Entry::Occupied(page) => page.into_mut(),
            std::collections::btree_map::Entry::Vacant(page) => {
                let mut data = vec![0; PAGE];
                let n = ranges.read_at(base, &mut data)?;
                data.truncate(n);
                page.insert(data)
            }
        };
        let data = page
            .get((offset - base) as usize..)
            .ok_or(io::ErrorKind::InvalidData)?;
        let n = buf.len().min(data.len());
        if let (Some(dst), Some(src)) = (buf.get_mut(..n), data.get(..n)) {
            dst.copy_from_slice(src);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaching_the_page_limit_stops_before_requesting_more_bytes() {
        let size = ((PAGES + 1) * PAGE) as u64;
        let input = size.to_be_bytes();
        let mut log = Vec::new();
        let ranges = Ranges::new(input.as_slice(), &mut log).unwrap();
        let pages = (0..PAGES).map(|n| ((n * PAGE) as u64, vec![7])).collect();
        let source = Segment {
            size,
            state: Mutex::new((ranges, Some(pages))),
        };
        let mut one = [0];
        assert_eq!(source.read_at(0, &mut one).unwrap(), 1);
        assert_eq!(one, [7]);
        assert!(source.read_at((PAGES * PAGE) as u64, &mut one).is_err());
        assert!(log.is_empty());
    }

    #[test]
    fn repeated_read_and_short_final_page_cost_one_request_each() {
        let size = (PAGE + 2) as u64;
        let mut input = size.to_be_bytes().to_vec();
        input.extend(vec![7; PAGE]);
        input.extend_from_slice(&[8, 9]);
        let mut log = Vec::new();
        let ranges = Ranges::new(input.as_slice(), &mut log).unwrap();
        let source = Segment {
            size,
            state: Mutex::new((ranges, Some(Pages::new()))),
        };
        for _ in 0..2 {
            let mut bytes = [0; 3];
            pieria_core::read_exact_at(&source, PAGE as u64 - 1, &mut bytes).unwrap();
            assert_eq!(bytes, [7, 8, 9]);
        }
        assert_eq!(log.len(), 26);
    }
}
