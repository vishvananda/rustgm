fn check(ok:bool){if !ok{let _=fail(0);}}
fn fail(n:u8)->u8{1/n}
fn main(){check(tools::twice(20)==40);check(tools::nested::one()==1);}
