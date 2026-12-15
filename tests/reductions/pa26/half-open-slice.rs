fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
fn f(b:&[u8])->&[u8]{&b[1..3]} fn main(){let a=[9u8,1,2,8];check(f(&a)[0]==1);}
