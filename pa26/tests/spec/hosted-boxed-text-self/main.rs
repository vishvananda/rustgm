trait View {
    fn text(&self) -> &str;
}
struct Message(String);
impl View for Message {
    fn text(&self) -> &str {
        &self.0
    }
}
impl From<String> for Box<dyn View + Send + Sync> {
    fn from(s: String) -> Self {
        Box::new(Message(s))
    }
}
impl From<&str> for Box<dyn View + Send + Sync + '_> {
    fn from(s: &str) -> Self {
        <Self as From<String>>::from(String::from(s))
    }
}
fn main() {
    let message = String::from("ok");
    let converted = Box::<dyn View + Send + Sync>::from(message.as_str());
    assert_eq!(converted.text(), "ok");
}
