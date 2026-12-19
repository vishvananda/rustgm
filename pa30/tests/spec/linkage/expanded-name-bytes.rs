macro_rules! exported {
    ($symbol:literal) => {
        #[unsafe(export_name = $symbol)]
        extern "C" fn exported(x: i32) -> i32 { x }
    };
}
exported!(b"pa30_bytes");
fn main() { let _ = exported(1); }
