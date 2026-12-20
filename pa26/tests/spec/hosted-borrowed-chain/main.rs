struct Table(Vec<u32>);

impl Table {
    fn get(&self, index: usize) -> Option<&u32> {
        self.0.get(index)
    }
}

#[cfg(not(escape))]
fn select(table: &Table, indices: Option<Vec<usize>>) -> Option<Vec<u32>> {
    let choose = |skip: u32, indices: Option<Vec<usize>>| {
        indices.map(|ids| {
            ids.into_iter()
                .filter_map(|id| table.get(id))
                .filter(|value| **value != skip)
                .map(|value| *value)
                .collect::<Vec<_>>()
        })
    };
    choose(3, indices)
}

#[cfg(escape)]
fn select(table: &Table, indices: Option<Vec<usize>>) -> Option<Vec<&'static u32>> {
    indices.map(|ids| {
        ids.into_iter()
            .filter_map(|id| table.get(id))
            .filter(|value| **value != 3)
            .collect::<Vec<_>>()
    })
}

fn main() {
    let table = Table(vec![2, 3, 5, 7]);
    #[cfg(not(escape))]
    {
        assert_eq!(
            select(&table, Some(vec![3, 8, 1, 2, 2])),
            Some(vec![7, 5, 5])
        );
        assert_eq!(select(&table, None), None);
    }
}
