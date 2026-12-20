enum Item {
    Block(Vec<Item>),
    Guard { yes: Vec<Item>, no: Vec<Item> },
    Pick { n: u8, option: Option<u8> },
}
fn rewrite(mut root: Vec<Item>) -> Option<Vec<Item>> {
    let [Item::Block(body)] = root.as_mut_slice() else {
        return None;
    };
    let guarded = matches!(body.as_slice(),[Item::Guard {no,..}] if no.is_empty());
    let body = if guarded {
        let Item::Guard { yes, .. } = &mut body[0] else {
            return None;
        };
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
fn pick() -> Item {
    Item::Pick {
        n: 2,
        option: Some(4),
    }
}
fn run(b: Vec<Item>) {
    let root = rewrite(vec![Item::Block(b)]).unwrap();
    let [Item::Block(body)] = root.as_slice() else {
        panic!()
    };
    let body = match body.as_slice() {
        [Item::Guard { yes, .. }] => yes,
        _ => body,
    };
    assert!(matches!(
        body.as_slice(),
        [Item::Pick {
            n: 3,
            option: Some(5)
        }]
    ));
}
fn main() {
    run(vec![pick()]);
    run(vec![Item::Guard {
        yes: vec![pick()],
        no: vec![],
    }]);
}
