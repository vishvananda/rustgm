struct Tag(u8);
impl Drop for Tag {
    fn drop(&mut self) {
        print!("{}", self.0);
    }
}

#[inline(never)]
fn run(take: bool) {
    let original = Tag(1);
    let _middle = Tag(2);
    let _last;
    if take {
        _last = original;
    } else {
        _last = Tag(3);
    }
    std::panic::resume_unwind(Box::new(4u8));
}

fn main() {
    for take in [true, false] {
        let payload = std::panic::catch_unwind(|| run(take)).unwrap_err();
        println!("{}", payload.downcast_ref::<u8>().unwrap());
    }
}
