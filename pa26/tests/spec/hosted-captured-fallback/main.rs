use std::sync::Arc;
type Action = Arc<dyn Fn(&mut u8) -> bool + Send + Sync>;
struct Rule {
    begin: Vec<Action>,
    end: Vec<Action>,
}
struct Source<'a> {
    named: &'a [Action],
    tag: &'a str,
}
fn count(left: Source<'_>, right: Source<'_>) -> usize {
    left.named.len() + right.named.len() + left.tag.len() + right.tag.len()
}
fn merge(left: &[Rule], right: &[Rule], left_tag: &str, right_tag: &str) -> Vec<usize> {
    (0..left.len())
        .map(|i| {
            let first = left.get(i);
            let second = right.get(i);
            let empty = Vec::new();
            let phase = |select: fn(&Rule) -> &Vec<Action>| {
                count(
                    Source {
                        named: first.map(select).unwrap_or(&empty),
                        tag: left_tag,
                    },
                    Source {
                        named: second.map(select).unwrap_or(&empty),
                        tag: right_tag,
                    },
                )
            };
            phase(|r| &r.begin) + phase(|r| &r.end)
        })
        .collect()
}
fn main() {
    let left = Rule {
        begin: vec![Arc::new(|_| true)],
        end: vec![],
    };
    assert_eq!(merge(&[left], &[], "A", "B"), vec![5]);
}
