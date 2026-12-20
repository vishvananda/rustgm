use std::fmt::Display;
struct Item {
    title: Option<String>,
}
impl Item {
    fn title<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.title
            .as_ref()
            .map(Box::new)
            .map(|c| c as Box<dyn Display>)
    }
}
fn main() {
    let item = Item {
        title: Some(String::from("sample")),
    };
    assert_eq!(item.title().unwrap().to_string(), "sample");
}
