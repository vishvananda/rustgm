fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Res<T,E>{Ok(T),Err(E)}
struct Er;
trait P{type Out;fn run(self)->Res<Self::Out,Er>;}
impl<F,T> P for F where F:FnOnce(&u8)->Res<T,Er>{type Out=T;fn run(self)->Res<T,Er>{let v=4;self(&v)}}
fn go<F:P>(f:F)->Res<F::Out,Er>{f.run()}
fn main(){let r=go(|x:&u8|Res::Ok(*x+1));check(match r{Res::Ok(v)=>v==5,Res::Err(_)=>false});}
