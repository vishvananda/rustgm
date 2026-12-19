extern crate provider;
mod paths {
    use crate::provider::call_f;
    pub fn crate_path() -> u8 { call_f!() }
    pub mod child {
        use super::super::provider::select;
        pub fn super_path() -> u8 { select!(2 | 3) }
    }
}
mod renamed {
    pub extern crate provider as dep;
    use self::dep::nested_export;
    pub fn self_path() -> u8 { nested_export!(1, 2) }
}
mod globbed {
    use crate::provider::*;
    pub fn glob_path() -> u8 { call_f!() + inner::g() + private_use() }
}
mod reexported {
    use crate::renamed::*;
    pub fn glob_binding() -> u8 { dep::call_f!() }
}
fn check(ok: bool) { if !ok { let _ = fail(0); } } fn fail(x: u8) -> u8 { 1 / x }
fn main() {
    check(paths::crate_path() == 40);
    check(paths::child::super_path() == 1);
    check(renamed::self_path() == 5);
    check(renamed::dep::select!(4) == 0);
    check(globbed::glob_path() == 47);
    check(reexported::glob_binding() == 40);
    check(crate::provider::nested_export!() == 2);
    check(self::provider::f() == 40);
}
