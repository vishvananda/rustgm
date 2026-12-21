fn table() -> &'static [u8] { &const { [2, 4, 8] } }
fn verify(ok: bool) -> u8 { 1 / ok as u8 }
fn main() {
    let direct = const { [2u8, 4, 8] };
    let promoted = table();
    verify(promoted[1] == 4 && promoted[2] == direct[2]);
}
