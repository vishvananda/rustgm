use std::borrow::Borrow;

trait Value {
    fn read(&self) -> u8;
}
struct Input(u8);
impl Value for Input {
    fn read(&self) -> u8 {
        self.0
    }
}
struct Holder(Input);

impl AsRef<dyn Value> for Holder {
    fn as_ref(&self) -> &(dyn Value + 'static) {
        &self.0
    }
}
impl AsRef<dyn Value + Send + Sync> for Holder {
    fn as_ref(&self) -> &(dyn Value + Send + Sync + 'static) {
        &self.0
    }
}

impl Borrow<dyn Value> for Holder {
    fn borrow(&self) -> &(dyn Value + 'static) {
        self.as_ref()
    }
}

fn main() {
    let h = Holder(Input(17));
    let v: &dyn Value = h.borrow();
    assert_eq!(v.read(), 17);
}
