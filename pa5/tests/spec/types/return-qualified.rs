trait Tr{type A;}
impl Tr for u8{type A=i32;}
fn f()->i32{return <i32 as Default>::default();}
fn g(x:bool)->i32{if x{return <i32 as Default>::default()}0}
fn h()->i32{loop{break <<u8 as Tr>::A as Default>::default();}}
fn r()->std::ops::Range<i32>{0..<i32 as Default>::default()}
fn main(){let _=(f(),g(true),h(),r());}
