use std::collections::BTreeMap;

struct Index {
    fields: BTreeMap<u8, Vec<u32>>,
}

impl Index {
    fn values<'a>(&'a self, other: &'a Index, k: u8) -> &'a [u32] {
        self.fields
            .get(&k)
            .or_else(|| other.fields.get(&k))
            .map_or::<&[u32], _>(&[], Vec::as_slice)
    }
}

fn main() {
    let a = Index {
        fields: BTreeMap::from([(1, vec![7])]),
    };
    let b = Index {
        fields: BTreeMap::from([(2, vec![8])]),
    };
    assert_eq!(a.values(&b, 1), [7]);
    assert_eq!(a.values(&b, 2), [8]);
    assert!(a.values(&b, 3).is_empty());
}
