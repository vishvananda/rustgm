#![feature(iter_array_chunks)]

const INPUT: [u32; 8] = [2, 3, 5, 7, 11, 13, 17, 19];

const fn offsets() -> u32 {
    let (chunks, tail) = INPUT.as_chunks::<3>();
    chunks[1][1] + 10 * tail[1] + chunks.len() as u32
}

const CONST_CHUNKS: u32 = offsets();

fn main() {
    let mut forward = INPUT.into_iter().map(|x| x + 1).array_chunks::<3>();
    let left = forward.next().unwrap();
    let right = forward.next().unwrap();
    let exhausted = forward.next().is_none() && forward.next().is_none();
    let remaining = forward.into_remainder().fold(0, |first, n| first * 100 + n);
    println!(
        "{}:{}:{} {}:{}:{} {exhausted} {remaining}",
        left[0], left[1], left[2], right[0], right[1], right[2]
    );

    let mut reverse = INPUT.into_iter().array_chunks::<3>();
    let right = reverse.next_back().unwrap();
    let left = reverse.next().unwrap();
    let exhausted = reverse.next_back().is_none();
    let remaining = reverse.into_remainder().fold(0, |first, n| first * 100 + n);
    println!("{} {} {exhausted} {remaining}", right[0], left[2]);

    let mut data = INPUT;
    let (chunks, tail) = data.as_chunks_mut::<3>();
    chunks[1][2] += 23;
    tail[0] *= 2;
    println!("{CONST_CHUNKS} {} {}", data[5], data[6]);
}
