trait Edges {
    type Item;
    fn children<'a>(&'a self, item: &'a Self::Item) -> &'a [Self::Item];
}

struct Grid([u8; 2]);

impl Edges for Grid {
    type Item = u8;

    fn children<'a>(&'a self, item: &'a u8) -> &'a [u8] {
        if *item == 0 { &self.0 } else { &[] }
    }
}

fn scan<S: Edges>(source: &S, root: &S::Item) -> usize {
    #[cfg(not(push))]
    let mut pending = vec![(root, 0)];
    #[cfg(push)]
    let mut pending = Vec::new();
    #[cfg(push)]
    pending.push((root, 0));

    let mut count = 0;
    while let Some((item, depth)) = pending.pop() {
        count += 1;
        if depth < 2 {
            for child in source.children(item) {
                pending.push((child, depth + 1));
            }
        }
    }
    #[cfg(escape)]
    let _: Vec<(&'static S::Item, i32)> = pending;
    count
}

fn main() {
    let root = 0;
    assert_eq!(scan(&Grid([1, 2]), &root), 3);
}
