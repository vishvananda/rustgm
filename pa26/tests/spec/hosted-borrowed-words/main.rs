use std::collections::HashSet;

#[cfg(not(escape))]
type Word<'a> = &'a str;
#[cfg(escape)]
type Word<'a> = &'static str;

fn token_sets(clauses: &[Vec<String>]) -> Vec<HashSet<Word<'_>>> {
    clauses
        .iter()
        .map(|clause| clause.iter().map(String::as_str).collect())
        .collect()
}

fn main() {
    let source = vec![
        vec![String::from("a"), String::from("b"), String::from("b")],
        vec![String::from("b")],
    ];
    let out = token_sets(&source);
    let [first, second] = out.as_slice() else {
        unreachable!()
    };
    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 1);
    assert_eq!(first.intersection(second).count(), 1);
}
