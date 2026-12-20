enum Item {
    Block(Vec<Item>),
    Guard { yes: Vec<Item>, no: Vec<Item> },
    Pick { n: u8, option: Option<u8> },
}
fn rewrite(mut root: Vec<Item>) -> Option<Vec<Item>> {
    let [Item::Block(body)] = root.as_mut_slice() else {
        return None;
    };
    let body = if let Item::Guard { yes, .. } = &mut body[0] {
        yes
    } else {
        body
    };
    let [
        Item::Pick {
            n,
            option: Some(value),
        },
    ] = body.as_slice()
    else {
        return None;
    };
    let next = Item::Pick {
        n: *n + 1,
        option: Some(*value + 1),
    };
    *body = vec![next];
    Some(root)
}
fn main() {}
