struct View<'a>(&'a [u8]);
fn history(x: &[u8]) -> View<'_> {
    View(x)
}
impl<'a> View<'a> {
    fn picks(&self) -> impl Iterator<Item = &'a u8> + 'a {
        self.0.iter().filter(move |x| **x != 0)
    }
}
fn ask(x: &[u8]) -> bool {
    history(x).picks().filter_map(|n| Some(n)).any(|n| *n == 42)
}
fn main() {
    let x = [42u8];
    let _ = 1u32 / (ask(&x) as u32);
}
