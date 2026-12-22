use std::hint::black_box;

#[unsafe(no_mangle)]
#[inline(never)]
pub fn row_bytes(count: usize, width: usize) -> (usize, bool) {
    count.overflowing_mul(width)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn clone_rows(rows: &Vec<Vec<u64>>) -> u64 {
    let copy = black_box(rows.clone());
    let mut sum = 0;
    for row in copy {
        sum += 1 + row.iter().sum::<u64>();
    }
    sum
}

fn main() {
    let max = usize::MAX;
    let edge = 1usize << 61;
    for (count, width, expected) in [
        (0, max, (0, false)),
        (max, 1, (max, false)),
        (edge - 1, 8, (max - 7, false)),
        (edge, 8, (0, true)),
        (edge + 1, 8, (8, true)),
        (max, max, (1, true)),
    ] {
        assert_eq!(row_bytes(black_box(count), width), expected);
        assert_eq!(row_bytes(black_box(width), count), expected);
    }

    let empty = vec![Vec::<u64>::new(); 512];
    assert_eq!(clone_rows(black_box(&empty)), 512);
    let mixed = vec![vec![], vec![1, 2, 3, 4], vec![], vec![9]];
    assert_eq!(clone_rows(black_box(&mixed)), 23);
    assert_eq!(mixed[1], [1, 2, 3, 4]);
    println!("row sizes ok");
}
