struct Entry {
    label: String,
}

struct Page {
    item: Entry,
}

fn walk<'a>(p: &'a Page, visit: &mut impl FnMut(&'a Page)) {
    visit(p);
}

impl Page {
    fn entries(&self) -> Vec<&Entry> {
        let mut entries = Vec::new();
        walk(self, &mut |p| {
            entries.extend(p.local().into_iter().map(|entry| entry));
        });
        entries
    }

    fn local(&self) -> Vec<&Entry> {
        vec![&self.item]
    }
}

fn main() {
    let page = Page {
        item: Entry {
            label: String::from("text"),
        },
    };
    assert_eq!(page.entries()[0].label, "text");
}
