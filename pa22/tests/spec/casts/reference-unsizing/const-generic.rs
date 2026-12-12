fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
fn cast<const N:usize>(p:&[u8;N])->&[u8]{p as &[u8]}fn main(){let a:&[u8]=cast(&[3,5]);check(a[1]==5);check(match a{[_,_]=>true,_=>false});}
