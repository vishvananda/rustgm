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
    fn entries(&self) -> impl Iterator<Item = &str> {
        let mut entries = Vec::new();
        walk(self, &mut |p| {
            entries.extend(
                Page {
                    item: Entry {
                        label: String::from("gone"),
                    },
                }
                .local(),
            );
        });
        entries.into_iter()
    }

    fn local(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.item.label.as_str())
    }
}

fn main() {
    let page = Page {
        item: Entry {
            label: String::from("text"),
        },
    };
    assert_eq!(page.entries().next().unwrap(), "text");
}
