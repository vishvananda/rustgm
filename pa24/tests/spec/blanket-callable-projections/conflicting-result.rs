fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Res<T,E>{Ok(T),Err(E)}
struct Er;
trait P{type Out;fn run(self)->Self::Out;}
impl<F,T> P for F where F:FnOnce(&u8)->Res<T,Er>{type Out=u8;fn run(self)->u8{let v=3;match self(&v){Res::Ok(_)=>v,Res::Err(_)=>0}}}
fn go<F:P>(f:F)->F::Out{f.run()}
fn main(){let r=go(|x:&u8|{if *x==0{return Res::Err(7u8);}Res::Ok(())});check(r==3);}
