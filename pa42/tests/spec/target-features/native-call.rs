#[target_feature(enable = "sse2")]
fn add_two(value: f64) -> f64 {
    value + 2.0
}

#[target_feature(enable = "sse2")]
fn matching_caller(value: f64) -> f64 {
    add_two(value)
}

unsafe extern "C" {
    fn observe_target_result(value: f64);
}

fn main() {
    unsafe { observe_target_result(matching_caller(40.0)) }
}
