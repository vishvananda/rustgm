fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Opt<X>{Some(X),None}
trait Width{fn width()->u8;}impl Width for u8{fn width()->u8{1}}impl Width for u16{fn width()->u8{2}}impl<'b> Width for &'b u16{fn width()->u8{3}}
trait It{type Item;fn next(&mut self)->Opt<Self::Item>;fn width(&self)->u8;}
struct E<X>(Opt<X>);
fn empty<X>()->E<X>{E(Opt::None)}
impl<X:Width> It for E<X>{type Item=X;fn next(&mut self)->Opt<X>{Opt::None}fn width(&self)->u8{X::width()}}
trait Tr<X>:It<Item=X>{}
impl<X,I:It<Item=X>> Tr<X> for I{}
fn count(o:&mut dyn Tr<u16>)->u8{match o.next(){Opt::Some(_)=>0,Opt::None=>o.width()}}
fn main(){let mut e=empty();check(count(&mut e)==2);}
