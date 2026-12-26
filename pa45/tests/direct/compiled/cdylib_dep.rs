unsafe extern "C" {
    fn shared_bump() -> usize;
}
pub fn bump() -> usize {
    unsafe { shared_bump() }
}
