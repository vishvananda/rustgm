#[unsafe(export_name = "increment-by-one")]
extern "C" fn increment(value: i32) -> i32 {
    value + 1
}

#[unsafe(export_name = "café")]
static NUMBER: i32 = 7;

unsafe extern "C" {
    #[link_name = "increment-by-one"]
    safe fn count(value: i32) -> i32;
    #[link_name = "café"]
    safe static OBSERVED: i32;
}

static CALLBACK: extern "C" fn(i32) -> i32 = count;

fn require(ok: bool) -> u8 {
    1 / ok as u8
}

fn main() {
    let _ = require(CALLBACK(OBSERVED) == 8);
    let _ = require(increment(NUMBER + 2) == 10);
}
