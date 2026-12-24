use super::*;

#[test]
fn every_cdf_ends_at_32768_with_no_count() {
    for q in [0, 40, 100, 255] {
        let mut cdfs = Cdfs::new(q);
        for table in ALL {
            for i in 0..table.count {
                let cdf = cdfs.get(table, i);
                let n = cdf.len() - 1;
                assert_eq!(cdf[n - 1], 32768, "table at {} cdf {i}", table.start);
                assert_eq!(cdf[n], 0);
                assert!(cdf[..n].windows(2).all(|w| w[0] <= w[1]));
            }
        }
    }
}

#[test]
fn the_tables_fill_the_buffer_once() {
    let mut at = 0;
    for table in ALL {
        assert_eq!(table.start, at);
        at = table.end();
    }
    assert_eq!(at, TOTAL);
}

#[test]
fn an_index_past_a_table_stays_inside_it() {
    let mut cdfs = Cdfs::new(0);
    let last = cdfs.get(SKIP, 2).to_vec();
    assert_eq!(cdfs.get(SKIP, 99), &last[..]);
}

#[test]
fn clearing_counts_leaves_the_distributions() {
    let mut cdfs = Cdfs::new(0);
    let before = cdfs.clone();
    cdfs.get(SKIP, 0)[2] = 7;
    cdfs.clear_counts();
    assert_eq!(cdfs, before);
}
