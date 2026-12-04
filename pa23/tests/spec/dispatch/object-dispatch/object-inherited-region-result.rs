fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Opt<X>{Some(X),None}
trait P{type A;fn get(&mut self)->Opt<Self::A>;}
trait T<'a>:P<A=&'a u8>{}
impl<'a> P for &'a u8{type A=&'a u8;fn get(&mut self)->Opt<&'a u8>{Opt::Some(*self)}}
impl<'a> T<'a> for &'a u8{}
fn via<I:P+?Sized>(x:&mut I)->Opt<I::A>{x.get()}
struct Wrap<I:?Sized>(I);
impl<I:P+?Sized> P for Wrap<I>{type A=I::A;fn get(&mut self)->Opt<I::A>{self.0.get()}}
fn direct<'a>(o:&mut (dyn T<'a>+'a))->u8{match via(o){Opt::Some(v)=>*v,Opt::None=>0}}
fn forwarded<'a>(o:&mut Wrap<dyn T<'a>+'a>)->u8{match o.get(){Opt::Some(v)=>*v,Opt::None=>0}}
fn main(){let v=7u8;let mut r=&v;check(direct(&mut r)==7);let mut w=Wrap(&v);check(forwarded(&mut w)==7);}
