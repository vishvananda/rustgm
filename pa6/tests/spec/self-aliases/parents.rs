pub struct Root;
mod outer {
    pub struct Near;
    mod middle {
        use self::super::super::*;
        use self::super::Near as Neighbor;
        pub fn make(_: Neighbor) -> Root {
            self::super::super::Root
        }
    }
    pub fn run() -> self::super::Root {
        middle::make(Near)
    }
}
fn main() {
    let _ = outer::run();
}
