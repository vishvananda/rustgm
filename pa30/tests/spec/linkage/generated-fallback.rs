#[unsafe(export_name = "rg.rem.f32")]
pub extern "C" fn requested_first(_: f32, _: f32) -> f32 {
    41.0
}

#[unsafe(export_name = "rg.internal.0.rg.rem.f32")]
pub extern "C" fn requested_second(_: f32, _: f32) -> f32 {
    43.0
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_observed_remainder(left: f32, right: f32) -> f32 {
    left % right
}

unsafe extern "C" {
    fn rg_observe_spelling();
}

fn main() {
    unsafe { rg_observe_spelling() }
}
