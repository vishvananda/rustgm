use std::ffi::{OsStr, OsString};
use std::sync::Arc;

struct Input(Vec<(OsString, OsString)>);
impl Input {
    fn pairs(&self) -> impl IntoIterator<Item = &(OsString, OsString)> {
        &self.0
    }
}
struct Command {
    fields: Vec<(Arc<OsStr>, Arc<OsStr>)>,
}
fn convert(input: &Input) -> Command {
    let mut command = Command { fields: Vec::new() };
    command.fields = input
        .pairs()
        .into_iter()
        .map(|(k, v)| (k.as_os_str().into(), v.as_os_str().into()))
        .collect();
    command
}
fn main() {
    let input = Input(vec![("hello".into(), "world".into())]);
    assert_eq!(&*convert(&input).fields[0].1, OsStr::new("world"));
}
