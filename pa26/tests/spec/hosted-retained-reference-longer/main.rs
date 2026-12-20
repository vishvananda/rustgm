use std::collections::BTreeSet;

struct Names<'a> {
    list: Vec<&'a str>,
}

impl<'a> Names<'a> {
    fn take(&mut self, values: Vec<&'a str>) {
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        self.list = values;
        self.list.retain(|name| seen.insert(*name));
    }
}

fn main() {
    let mut names = Names { list: Vec::new() };
    names.take(vec!["tea", "cake", "tea"]);
    assert_eq!(names.list, vec!["tea", "cake"]);
}
