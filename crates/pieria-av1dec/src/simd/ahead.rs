//! Asking the memory for rows of a plane before they are read. The rows of a block lie a
//! picture's width apart, which small processors don't see coming: each would be waited for by
//! itself, and asked for together they arrive together. It changes no result.

/// Asks for the `width` samples from `at` on, 64 bytes at most, of `rows` rows that lie `stride`
/// apart in `data`.
#[inline(always)]
pub(crate) fn rows<T>(data: &[T], [at, width]: [usize; 2], stride: usize, rows: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let rows = data
            .get(at..)
            .unwrap_or_default()
            .chunks(stride.max(1))
            .take(rows);
        for row in rows {
            let row = row.get(..width).unwrap_or(row);
            if let (Some(first), Some(last)) = (row.first(), row.last()) {
                super::x86::ahead(first);
                let line = |sample: &T| std::ptr::from_ref(sample).addr() / 64;
                if line(first) != line(last) {
                    super::x86::ahead(last);
                }
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (data, at, width, stride, rows);
}
