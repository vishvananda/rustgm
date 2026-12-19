fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Fixed<T>(T,fn(T)->T);
impl<T:PartialEq> PartialEq for Fixed<T>{fn eq(&self,o:&Fixed<T>)->bool{self.0==o.0}}
fn same<T>(x:T)->T{x}
static TEN:u8=10;
fn main(){let lhs:Fixed<&'static u8>=Fixed(&TEN,same);let local=10u8;check(lhs==Fixed(&local,same));}
