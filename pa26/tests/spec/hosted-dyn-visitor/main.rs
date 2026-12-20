use std::collections::BTreeMap;
struct Tag(String);
struct Mapper<'a> {
    tags: &'a mut dyn FnMut(&mut Tag),
    ids: &'a mut dyn FnMut(&mut u32),
}
fn visit(mut input: u32, visitor: &mut dyn FnMut(u32)) {
    visitor(input);
    input += 1;
    visitor(input);
}
fn change(input: &[u32]) -> String {
    #[cfg(not(wrong_input))]
    let mut declared = Vec::new();
    #[cfg(wrong_input)]
    let mut declared: Vec<u16> = Vec::new();
    let mut declare = |id| {
        if !declared.contains(&id) {
            declared.push(id);
        }
    };
    for id in input {
        visit(*id, &mut declare);
    }
    let mut fresh = BTreeMap::new();
    let mut next = 0u32;
    for old in declared {
        fresh.insert(old, next);
        next += 1;
    }
    let mut tags = |tag: &mut Tag| {
        tag.0.push_str("hi");
    };
    let mut ids = |id: &mut u32| {
        if let Some(mapped) = fresh.get(id) {
            *id = *mapped;
        }
    };
    let mapper = Mapper {
        tags: &mut tags,
        ids: &mut ids,
    };
    let mut id = 14;
    let mut tag = Tag(String::from("ok"));
    (mapper.tags)(&mut tag);
    (mapper.ids)(&mut id);
    assert_eq!(id, 1);
    tag.0
}
fn main() {
    assert_eq!(change(&[13, 15]), "okhi");
}
