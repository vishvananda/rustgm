#[derive(PartialEq)]
struct Record<T>(T);

impl PartialEq for Record<u8> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn main() {}
