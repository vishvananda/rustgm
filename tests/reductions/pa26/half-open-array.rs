fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
fn main(){let a=[9u8,1,2,8];let s=&a[1..3];check(s.len()==2);}
