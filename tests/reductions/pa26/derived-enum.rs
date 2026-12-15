fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
#[derive(PartialEq)]
enum E { A, B(u16, u8), C { x: u32 } }
fn main(){ check(E::A==E::A); check(E::B(1,2)!=E::B(1,3)); check(E::C{x:4}==E::C{x:4}); check(E::A!=E::C{x:1}); }
