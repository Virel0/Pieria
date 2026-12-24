use pieria_core::Limits;

use super::*;
use crate::plane::Sample;
use crate::pool::Pools;

/// A picture of 100 by 70 samples, each line its own number in every plane.
fn numbered(bit_depth: u32, monochrome: bool) -> Image {
    let mut image = Image::pooled(
        [100, 70],
        bit_depth,
        monochrome,
        &Limits::default(),
        &Pools::default(),
    )
    .unwrap();
    of_either!(&mut image, p => for plane in &mut p.planes {
        let width = plane.width.max(1);
        for (y, row) in plane.data.chunks_mut(width).enumerate() {
            row.fill(Sample::new(y as i32 + 1));
        }
    });
    image
}

/// Makes the first `lines` luma lines of `image` final, and says so.
fn publish(finished: &Finished, image: &mut Image, lines: usize) {
    of_either!(image, p => p.publish(lines));
    finished.publish(lines);
}

/// How many lines of each plane are there, all checked to hold their numbers.
fn lines_there(finished: &Finished) -> [usize; 3] {
    of_either!(finished.view(), p => p.planes.map(|plane| {
        let rows = plane.data.chunks(plane.width.max(1)).enumerate();
        rows.map(|(y, row)| {
            assert!(row.iter().all(|&s| Into::<i32>::into(s) == y as i32 + 1));
        })
        .count()
    }))
}

#[test]
fn lines_come_from_the_top_with_chromas_beside_them() {
    for (bit_depth, monochrome) in [(8, false), (10, false), (8, true), (10, true)] {
        let image = numbered(bit_depth, monochrome);
        let whole = Finished::whole(image.clone());
        let part = Finished::new(whole.shape);
        let mut image = image;
        assert_eq!(lines_there(&part), [0; 3]);
        part.begin(image.shared());
        assert_eq!(lines_there(&part), [0; 3]);
        let chroma = |n: usize| if monochrome { 0 } else { n };
        for lines in [24, 56, 40] {
            publish(&part, &mut image, lines);
            let there = lines.max(if lines == 40 { 56 } else { 0 });
            let half = chroma(there / 2);
            assert_eq!(lines_there(&part), [there, half, half]);
        }
        // The frame's last line brings those held past it.
        publish(&part, &mut image, 70);
        for f in [&part, &whole] {
            assert_eq!(lines_there(f), [128, chroma(64), chroma(64)]);
        }
    }
}

#[test]
fn a_reader_waits_for_its_lines_alone() {
    let mut image = numbered(8, false);
    let finished = Finished::new(Finished::whole(image.clone()).shape);
    finished.begin(image.shared());
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            finished.wait(20);
            assert!(lines_there(&finished)[0] >= 20);
        });
        for lines in [12, 28] {
            publish(&finished, &mut image, lines);
        }
        reader.join().unwrap();
    });
    // A frame given up keeps nobody waiting, with no more lines than were made.
    finished.give_up();
    finished.wait(usize::MAX);
    assert_eq!(lines_there(&finished), [28, 14, 14]);
}
