#![no_std]

use core::slice::SliceIndex;

pub struct Row([i64; 4]);

impl<I: SliceIndex<[i64]>> core::ops::Index<I> for Row {
    type Output = I::Output;
    fn index(&self, index: I) -> &Self::Output {
        &self.0[index]
    }
}

pub fn total(cols: &[Row]) -> i64 {
    (0..4)
        .map(|c| cols.iter().map(|col| col[c]).sum::<i64>())
        .sum()
}
