use super::{Cdfs, at};

/// Every CDF in `table` (of `len` entries) rises to 32768 and ends in a zero count.
fn well_formed(name: &str, table: &[u16], len: usize) {
    assert_eq!(table.len() % len, 0, "{name}");
    for (i, cdf) in table.chunks(len).enumerate() {
        let (count, values) = cdf.split_last().unwrap();
        assert_eq!(*count, 0, "{name} {i}");
        assert_eq!(*values.last().unwrap(), 32768, "{name} {i}");
        assert!(
            values.windows(2).all(|w| w[0] <= w[1]),
            "{name} {i}: {values:?}"
        );
    }
}

#[test]
fn the_copied_defaults_are_cdfs() {
    for q in [0, 21, 61, 121] {
        let c = Cdfs::new(q);
        well_formed("y_mode", &c.y_mode, 14);
        well_formed("uv_mode_cfl", &c.uv_mode_cfl, 15);
        well_formed("angle_delta", &c.angle_delta, 8);
        well_formed("partition_8", &c.partition_8, 5);
        well_formed("partition_16", &c.partition_16, 11);
        well_formed("partition_32", &c.partition_32, 11);
        well_formed("partition_64", &c.partition_64, 11);
        well_formed("skip", &c.skip, 3);
        well_formed("tx_set1", &c.tx_set1, 8);
        well_formed("tx_set2", &c.tx_set2, 6);
        let k = &c.coeff;
        well_formed("txb_skip", &k.txb_skip, 3);
        well_formed("eob_pt_16", &k.eob_pt_16, 6);
        well_formed("eob_pt_64", &k.eob_pt_64, 8);
        well_formed("eob_pt_256", &k.eob_pt_256, 10);
        well_formed("eob_pt_1024", &k.eob_pt_1024, 12);
        well_formed("eob_extra", &k.eob_extra, 3);
        well_formed("dc_sign", &k.dc_sign, 3);
        well_formed("coeff_base_eob", &k.coeff_base_eob, 4);
        well_formed("coeff_base", &k.coeff_base, 5);
        well_formed("coeff_br", &k.coeff_br, 5);
    }
}

#[test]
fn entries_match_the_specification_where_spot_checked() {
    // Default_Skip_Cdf's contexts, and the first of Default_Intra_Frame_Y_Mode_Cdf (10.3).
    let c = Cdfs::new(0);
    assert_eq!(c.skip, [31671, 32768, 0, 16515, 32768, 0, 4576, 32768, 0]);
    assert_eq!(&c.y_mode[..3], &[15588, 17027, 19338]);
    // Default_Dc_Sign_Cdf is written as products in the text: 128 * 125 and so on.
    assert_eq!(&c.coeff.dc_sign[..3], &[128 * 125, 32768, 0]);
    // The quantizer contexts differ: Default_Txb_Skip_Cdf's first entry of each.
    let firsts: Vec<u16> = [0, 21, 61, 121]
        .iter()
        .map(|&q| Cdfs::new(q).coeff.txb_skip[0])
        .collect();
    assert_eq!(firsts[0], 31849);
    assert!(firsts.windows(2).any(|w| w[0] != w[1]));
}

#[test]
fn at_picks_one_cdf_and_refuses_past_the_end() {
    let mut c = Cdfs::new(0);
    assert_eq!(at(&mut c.skip, 2, 3).unwrap(), &[4576, 32768, 0]);
    assert!(at(&mut c.skip, 3, 3).is_err());
}

#[test]
fn the_inter_defaults_are_cdfs_with_entries_as_specified() {
    let k = Cdfs::new(0).inter;
    for (name, table, len) in [
        ("y_mode", &k.y_mode[..], 14),
        ("is_inter", &k.is_inter[..], 3),
        ("single_ref", &k.single_ref[..], 3),
        ("new_mv", &k.new_mv[..], 3),
        ("zero_mv", &k.zero_mv[..], 3),
        ("ref_mv", &k.ref_mv[..], 3),
        ("drl_mode", &k.drl_mode[..], 3),
        ("tx_set1", &k.tx_set1[..], 17),
        ("tx_set2", &k.tx_set2[..], 13),
        ("tx_set3", &k.tx_set3[..], 3),
        ("mv joint", &k.mv.joint[..], 5),
        ("mv class", &k.mv.class[..], 12),
        ("mv class0_bit", &k.mv.class0_bit[..], 3),
        ("mv class0_fr", &k.mv.class0_fr[..], 5),
        ("mv class0_hp", &k.mv.class0_hp[..], 3),
        ("mv sign", &k.mv.sign[..], 3),
        ("mv bit", &k.mv.bit[..], 3),
        ("mv fr", &k.mv.fr[..], 5),
        ("mv hp", &k.mv.hp[..], 3),
    ] {
        well_formed(name, table, len);
    }
    // Default_Is_Inter_Cdf's first context and Default_Y_Mode_Cdf's first entry (10.3).
    assert_eq!(&k.is_inter[..3], &[806, 32768, 0]);
    assert_eq!(k.y_mode[0], 22801);
    // The motion vector CDFs written once in 10.3 are copied for both components, the
    // products of the text worked out.
    assert_eq!(k.mv.class0_hp, [160 * 128, 32768, 0, 160 * 128, 32768, 0]);
    assert_eq!(&k.mv.bit[..3], &[136 * 128, 32768, 0]);
    assert_eq!(&k.mv.bit[..30], &k.mv.bit[30..]);
}

#[test]
fn loading_sets_every_count_to_zero_and_keeps_the_values() {
    // Adapt every CDF of every table, then load: the probabilities stay, the counts go.
    let mut c = Cdfs::new(100);
    let before = Cdfs::new(100);
    for (table, len) in c.tables_mut() {
        for cdf in table.chunks_mut(len) {
            if let Some((count, values)) = cdf.split_last_mut() {
                *count = 7;
                values[0] = values[0].saturating_sub(1);
            }
        }
    }
    let loaded = c.loaded();
    let mut seen = 0;
    let mut l = loaded.clone();
    let mut b = before.clone();
    for ((table, len), (default, _)) in l.tables_mut().into_iter().zip(b.tables_mut()) {
        for (cdf, d) in table.chunks(len).zip(default.chunks(len)) {
            assert_eq!(cdf[len - 1], 0);
            assert_eq!(cdf[0], d[0].saturating_sub(1));
            assert_eq!(cdf[len - 2], 32768);
            seen += 1;
        }
    }
    assert!(seen > 1000, "{seen}");
}

#[test]
fn places_name_every_entry_in_flat_order() {
    let entries = size_of::<Cdfs>() / size_of::<u16>();
    assert!(entries <= usize::from(u16::MAX), "a place fits 16 bits");
    let places = Cdfs::places().flat();
    assert_eq!(places.len(), entries, "every table is listed");
    assert!(places.iter().copied().eq(0..entries as u16));
    // A table's entries lie where its places say.
    let flat = Cdfs::new(100).flat();
    let (c, p) = (Cdfs::new(100), Cdfs::places());
    for (table, at) in [
        (&c.skip[..], p.skip[0]),
        (&c.coeff.coeff_base[..], p.coeff.coeff_base[0]),
        (&c.inter.mv.hp[..], p.inter.mv.hp[0]),
    ] {
        assert_eq!(&flat[usize::from(at)..][..table.len()], table);
    }
}

#[test]
fn flat_cdfs_come_back_as_they_were() {
    let mut c = Cdfs::new(61);
    c.skip[0] = 4321;
    c.inter.mv.hp[5] = 7;
    c.coeff.coeff_br[1049] = 31;
    let flat = c.flat();
    let back = Cdfs::from_flat(&flat).unwrap();
    assert_eq!(
        (back.skip[0], back.inter.mv.hp[5], back.coeff.coeff_br[1049]),
        (4321, 7, 31)
    );
    assert_eq!(back.flat(), flat);
    assert!(Cdfs::from_flat(&flat[..flat.len() - 1]).is_none());
}
