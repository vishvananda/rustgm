struct Choices {
    groups: Vec<Group>,
}

struct Group {
    targets: Vec<u8>,
}

fn targets<'a>(input: Option<&'a Choices>, key: &u8) -> &'a [u8] {
    input
        .and_then(|v| v.groups.iter().find(|group| group.targets[0] == *key))
        .map_or(&[], |group| group.targets.as_slice())
}

fn main() {
    let g = Choices {
        groups: vec![Group {
            targets: vec![1, 3],
        }],
    };
    assert_eq!(targets(Some(&g), &1), [1, 3]);
    assert!(targets(None, &2).is_empty());
}
