struct Table(Vec<u8>);

impl Table {
    fn matching<'a, T: 'a>(
        &'a self,
        rows: impl Iterator<Item = (T, u8)> + 'a,
    ) -> impl Iterator<Item = (T, &'a [u8])> + 'a {
        rows.filter_map(|(key, index)| self.0.get(index as usize..).map(|ids| (key, ids)))
    }
}

fn main() {
    let table = Table(vec![7]);
    for n in [5, 10, 15] {
        let mut visits = 0;
        let rows = (0..n).map(|i| {
            visits += 1;
            (i, if i % 5 == 0 { 0u8 } else { 2u8 })
        });
        let mut hits = 0;
        for (i, ids) in table.matching(rows) {
            assert_eq!(i, hits * 5);
            assert_eq!(ids, [7]);
            hits += 1;
        }
        assert_eq!((visits, hits), (n, n / 5));
    }
}
