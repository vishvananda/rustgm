use models::Definition;

// The runner writes a separate initializer per row. A repeated expression
// would give the compiler just one element and a repetition count.
include!("rows.rs");

fn main() {
    let mut sum = 0;
    for row in std::hint::black_box(&TABLE) {
        assert!(row.related.is_empty() && row.actions.is_empty());
        assert!(row.labels.is_empty() && row.successors.is_empty() && row.overrides.is_empty());
        sum += u64::from(row.id);
        for &weight in row.weights {
            sum += weight;
        }
    }
    println!("{sum}");
}
