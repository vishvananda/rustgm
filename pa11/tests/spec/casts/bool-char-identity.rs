fn check(ok: bool) { if !ok { let _ = failure(0); } }
fn failure(zero: i32) -> i32 { 1 / zero }
fn eq_bool(a: bool, b: bool) -> bool { a == b }
fn eq_char(a: char, b: char) -> bool { a == b }
fn main() {
    let t = true;
    let f = false;
    let c = 'A';
    check(t as bool);
    check(!(f as bool));
    check(eq_bool(true, t as _));
    check(eq_bool(false, f as _));
    check(c as char == 'A');
    check(eq_char('A', c as _));
}
