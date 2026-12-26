pub struct Marker;
impl PartialEq<Marker> for i32 {
    fn eq(&self, _: &Marker) -> bool { false }
}
