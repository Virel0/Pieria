//! One private read cache for the video and audio passes of a single request. No
//! source identifiers, cross-process reuse, persistent files or extra host budget.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use super::*;
use crate::remux::segment::{Request, copy};

const PAGE: usize = 64 * 1024;
const WINDOW: usize = 8;
// A four-second cut at 24 Mb/s can separate the video and audio readers.
// Spend the larger window only when there is a second reader.
const PAIRED_BYTES: usize = 12 * 1024 * 1024;
const PAGES: usize = 32 * 1024 * 1024 / PAGE;

pub(super) fn run(
    input: impl Read + Send,
    output: impl Write + Send,
    request: Request,
) -> Result<(), Failure> {
    with_source(
        input,
        output,
        request.aac.is_some().then(Pages::default),
        |source| copy(source, request, &Limits::default()),
        |out, bytes| out.write_all(&bytes),
    )
}

/// One bounded look at the source, which holds its own pages and counts every byte.
pub(super) fn check(options: &pieria_check::Options) -> Result<(), Failure> {
    with_source(
        io::stdin(),
        io::stdout(),
        None,
        |source| pieria_check::check(source, options, &Limits::default()).map_err(failure),
        |out, report| serde_json::to_writer(out, &report).map_err(io::Error::from),
    )
}

/// The host can opt into larger pages for a complete, authorized source.
pub(crate) enum ReadWindow {
    Video,
    Paired,
    Batched,
}

/// Serve one video transcode. Its working set moves as the encoder proceeds.
pub(crate) fn transcode(
    window: ReadWindow,
    run: impl FnOnce(&(dyn Source + Sync)) -> Result<u64, Failure>,
) -> Result<(), Failure> {
    with_source(
        io::stdin(),
        io::stdout(),
        Some(Pages::moving(window)),
        |source| run(source),
        |out, count| writeln!(out, "{{\"segments\":{count}}}"),
    )
}

/// Run a threaded job and send its answer once all the readers have stopped.
fn with_source<R: Read + Send, W: Write + Send, T>(
    input: R,
    output: W,
    cache: Option<Pages>,
    run: impl FnOnce(&Segment<R, W>) -> Result<T, Failure>,
    write: impl FnOnce(&mut W, T) -> io::Result<()>,
) -> Result<(), Failure> {
    // Unlocked host handles can be shared with the decoder. Keep the lock
    // over each request and reply pair so reads can never interleave.
    let ranges = Ranges::new(input, output)?;
    let source = Segment {
        size: ranges.size,
        state: Mutex::new((ranges, cache)),
    };
    let result = run(&source);
    let (ranges, _) = source.state.into_inner().map_err(|_| read_failure())?;
    ranges.send(result, write)
}

#[derive(Default)]
struct Pages {
    data: BTreeMap<u64, Vec<u8>>,
    batched: bool,
    // A single remux cut must fit its existing budget. A transcode may span
    // the film, so keep only the last few pages brought in, for both readers.
    window: Option<(usize, VecDeque<u64>)>,
}

impl Pages {
    fn moving(window: ReadWindow) -> Self {
        let limit = match window {
            ReadWindow::Video => WINDOW,
            ReadWindow::Paired => PAIRED_BYTES / PAGE,
            ReadWindow::Batched => PAIRED_BYTES / MAX_READ,
        };
        Self {
            batched: matches!(window, ReadWindow::Batched),
            window: Some((limit, VecDeque::new())),
            ..Self::default()
        }
    }

    fn make_room(&mut self, base: u64) -> io::Result<()> {
        if !self.data.contains_key(&base) {
            if let Some((limit, order)) = &mut self.window {
                if order.len() == *limit
                    && let Some(old) = order.pop_front()
                {
                    self.data.remove(&old);
                }
                order.push_back(base);
            } else if self.data.len() >= PAGES {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }
}

/// A shared range reader for one host job.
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
        let length = if pages.batched { MAX_READ } else { PAGE };
        let base = offset / length as u64 * length as u64;
        pages.make_room(base)?;
        let page = match pages.data.entry(base) {
            std::collections::btree_map::Entry::Occupied(page) => page.into_mut(),
            std::collections::btree_map::Entry::Vacant(page) => {
                let mut data = vec![0; length];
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
    fn a_transcode_reuses_recent_reads_and_reloads_evicted_pages() {
        let size = ((WINDOW + 1) * PAGE) as u64;
        let mut input = size.to_be_bytes().to_vec();
        for n in 0..=WINDOW {
            input.extend(vec![n as u8; PAGE]);
        }
        input.extend(vec![0; PAGE]);
        let mut log = Vec::new();
        let ranges = Ranges::new(input.as_slice(), &mut log).unwrap();
        let source = Segment {
            size,
            state: Mutex::new((ranges, Some(Pages::moving(ReadWindow::Video)))),
        };
        for n in (0..=WINDOW).chain([1, WINDOW, 0]) {
            let mut one = [0];
            assert_eq!(source.read_at((n * PAGE) as u64, &mut one).unwrap(), 1);
            assert_eq!(one, [n as u8]);
        }
        assert_eq!(log.len(), (WINDOW + 2) * 13);
    }

    #[test]
    fn copied_audio_can_revisit_a_cut_before_its_oldest_page_leaves() {
        // One reader gets ahead. The other catches up in a separate pass.
        // A repeat hit must neither refresh arrival order nor cost a host read.
        let pages = 12 * 1024 * 1024 / PAGE;
        let size = ((pages + 1) * PAGE) as u64;
        let mut input = size.to_be_bytes().to_vec();
        for n in (0..=pages).chain([0]) {
            input.extend(vec![n as u8; PAGE]);
        }
        let mut log = Vec::new();
        let ranges = Ranges::new(input.as_slice(), &mut log).unwrap();
        let source = Segment {
            size,
            state: Mutex::new((ranges, Some(Pages::moving(ReadWindow::Paired)))),
        };
        for n in (0..pages).chain(0..pages).chain([0, pages, 1, 0]) {
            let mut one = [0];
            assert_eq!(source.read_at((n * PAGE + 9) as u64, &mut one).unwrap(), 1);
            assert_eq!(one, [n as u8]);
        }
        assert_eq!(
            source.state.lock().unwrap().1.as_ref().unwrap().data.len(),
            pages
        );
        assert_eq!(log.len(), (pages + 2) * 13);
    }

    #[test]
    fn reaching_the_page_limit_stops_before_requesting_more_bytes() {
        let size = ((PAGES + 1) * PAGE) as u64;
        let input = size.to_be_bytes();
        let mut log = Vec::new();
        let ranges = Ranges::new(input.as_slice(), &mut log).unwrap();
        let pages = (0..PAGES).map(|n| ((n * PAGE) as u64, vec![7])).collect();
        let source = Segment {
            size,
            state: Mutex::new((
                ranges,
                Some(Pages {
                    data: pages,
                    ..Pages::default()
                }),
            )),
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
            state: Mutex::new((ranges, Some(Pages::default()))),
        };
        for _ in 0..2 {
            let mut bytes = [0; 3];
            pieria_core::read_exact_at(&source, PAGE as u64 - 1, &mut bytes).unwrap();
            assert_eq!(bytes, [7, 8, 9]);
        }
        assert_eq!(log.len(), 26);
    }

    #[test]
    fn batched_reads_share_one_request_and_keep_the_same_byte_limit() {
        let pages = 12 * 1024 * 1024 / MAX_READ;
        let size = (pages * MAX_READ + 2) as u64;
        let mut input = size.to_be_bytes().to_vec();
        for n in 0..pages {
            input.extend(vec![n as u8; MAX_READ]);
        }
        input.extend([91, 92]);
        input.extend(vec![0; MAX_READ]);
        let mut log = Vec::new();
        let source = Segment {
            size,
            state: Mutex::new((
                Ranges::new(input.as_slice(), &mut log).unwrap(),
                Some(Pages::moving(ReadWindow::Batched)),
            )),
        };
        for n in 0..pages {
            for offset in [0, PAGE, PAGE * 2, MAX_READ - 1] {
                let mut byte = [0];
                assert_eq!(
                    source
                        .read_at((n * MAX_READ + offset) as u64, &mut byte)
                        .unwrap(),
                    1
                );
                assert_eq!(byte, [n as u8]);
            }
        }
        let mut tail = [0; 3];
        pieria_core::read_exact_at(&source, size - 3, &mut tail).unwrap();
        assert_eq!(tail, [(pages - 1) as u8, 91, 92]);
        assert_eq!(source.read_at(size, &mut tail).unwrap(), 0);
        assert_eq!(source.read_at(0, &mut tail).unwrap(), 3);
        let (_, cache) = source.state.into_inner().unwrap();
        let pages_by_offset = cache.unwrap().data;
        assert_eq!(pages_by_offset.len(), pages);
        assert!(pages_by_offset.values().map(Vec::capacity).sum::<usize>() <= 12 * 1024 * 1024);
        assert_eq!(log.len(), (pages + 2) * 13);
        assert_eq!(&log[9..13], &262144_u32.to_be_bytes());
        assert_eq!(&log[pages * 13 + 9..pages * 13 + 13], &2_u32.to_be_bytes());
        assert_eq!(
            &log[(pages + 1) * 13 + 1..(pages + 1) * 13 + 9],
            &0_u64.to_be_bytes()
        );
    }

    #[test]
    fn a_short_batch_never_exposes_a_prefix_or_issues_a_second_request() {
        let size = MAX_READ as u64;
        let mut input = size.to_be_bytes().to_vec();
        input.extend(vec![7; PAGE]);
        let mut log = Vec::new();
        let source = Segment {
            size,
            state: Mutex::new((
                Ranges::new(input.as_slice(), &mut log).unwrap(),
                Some(Pages::moving(ReadWindow::Batched)),
            )),
        };
        for _ in 0..2 {
            let mut byte = [0];
            assert!(source.read_at(0, &mut byte).is_err());
            assert_eq!(byte, [0]);
        }
        assert_eq!(log.len(), 13);
    }
}
