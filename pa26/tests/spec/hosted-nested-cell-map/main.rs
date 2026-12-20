struct Row {
    cells: Vec<Vec<usize>>,
    tag: char,
}

fn entries(rows: &[Row]) -> Vec<(usize, usize, usize, char)> {
    rows.iter()
        .flat_map(|row| {
            row.cells.iter().enumerate().flat_map(move |(slot, cell)| {
                #[cfg(local)]
                let cell = cell.clone();
                cell.iter().map(move |value| (1, slot, *value, row.tag))
            })
        })
        .collect()
}

fn main() {
    let rows = [
        Row {
            cells: vec![vec![2, 3], vec![7]],
            tag: 'x',
        },
        Row {
            cells: vec![vec![5]],
            tag: 'y',
        },
    ];
    let result = entries(&rows);
    for (_, slot, value, tag) in result {
        println!("{tag} {slot} {value}");
    }
}
