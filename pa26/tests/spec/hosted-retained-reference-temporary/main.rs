use std::collections::BTreeSet;

struct Names {
    list: Vec<&'static str>,
}

impl Names {
    fn take(&mut self, values: Vec<&'static str>) {
        let mut seen = BTreeSet::new();
        self.list = values;
        self.list
            .retain(|name| seen.insert(String::from(*name).as_str()));
    }
}

fn main() {
    let mut names = Names { list: Vec::new() };
    names.take(vec!["tea", "cake", "tea"]);
    assert_eq!(names.list, vec!["tea", "cake"]);
}
