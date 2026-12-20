struct Choices {
    groups: Vec<Group>,
}

#[derive(Clone, Copy)]
struct Target(u8);

struct Group {
    targets: Vec<Target>,
}

fn targets<'a>(input: Option<&'a Choices>, key: &u8) -> &'a [Target] {
    if *key == 0 {
        return &[];
    }
    input
        .and_then(|v| v.groups.iter().find(|group| group.targets[0].0 == *key))
        .map_or(&[], |group| group.targets.as_slice())
}

fn main() {
    let g = Choices {
        groups: vec![Group {
            targets: vec![Target(1), Target(3)],
        }],
    };
    assert_eq!(targets(Some(&g), &1)[1].0, 3);
    assert!(targets(None, &2).is_empty());
    assert!(targets(Some(&g), &0).is_empty());
}
