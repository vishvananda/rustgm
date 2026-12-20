macro_rules! declare {
    () => {
        pub struct Entry;
    };
}
pub(crate) use declare;
mod outer {
    mod inner {
        self::super::super::declare!();
        pub fn build() {
            let _ = Entry;
        }
    }
    pub fn run() {
        inner::build();
    }
}
fn main() {
    outer::run();
}
