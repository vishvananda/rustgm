struct Table<const N: usize>;

impl<const N: usize> Table<N> {
    const fn size<const M: usize>() -> usize {
        N * 10 + M
    }
}

const TOTAL: usize = Table::<4>::size::<3>();
const _: [(); 43] = [(); TOTAL];
