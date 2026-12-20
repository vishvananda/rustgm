#[derive(PartialEq)]
struct Model<T>(Vec<T>);

struct Source(std::sync::Arc<u8>);

impl Source {
    fn same(&self, other: &u8) -> bool {
        fn key(value: &u8) -> impl PartialEq {
            (
                Model(vec![(*value, Some("tag".to_string()))]),
                vec![*value as usize],
            )
        }
        key(&self.0) == key(other)
    }
}

fn borrowed<T: PartialEq>(value: T) -> impl PartialEq {
    (value, 4usize)
}

fn different(a: &u8, b: &u8) -> bool {
    borrowed(a) != borrowed(b)
}

fn main() {
    let source = Source(std::sync::Arc::new(8));
    assert!(source.same(&8));
    assert!(!source.same(&7));
    assert!(different(&20, &30));
    assert!(!different(&9, &9));
}
