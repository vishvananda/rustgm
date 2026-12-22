struct DropMe;
impl Drop for DropMe {
    fn drop(&mut self) {}
}
enum Role {
    Stored(DropMe),
    Direct(u16),
}
const N: u16 = match Role::Direct(11) {
    Role::Direct(n) => n,
    Role::Stored(_) => 0,
};
fn main() {
    let _ = 1 / ((N == 11) as i32);
}
