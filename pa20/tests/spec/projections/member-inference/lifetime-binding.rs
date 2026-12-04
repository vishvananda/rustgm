fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Opt<X>{Some(X),None}
trait Width{fn width()->u8;}impl Width for u8{fn width()->u8{1}}impl Width for u16{fn width()->u8{2}}impl<'b> Width for &'b u16{fn width()->u8{3}}
trait It{type Item;fn next(&mut self)->Opt<Self::Item>;fn width(&self)->u8;}
struct E<X>(Opt<X>);
fn empty<X>()->E<X>{E(Opt::None)}
impl<X:Width> It for E<X>{type Item=X;fn next(&mut self)->Opt<X>{Opt::None}fn width(&self)->u8{X::width()}}
trait Tr<'a,T:'a>:It<Item=&'a T>{}
impl<'a,T:'a,I:It<Item=&'a T>> Tr<'a,T> for I{}
fn count<'a>(o:&mut (dyn Tr<'a,u16>+'a))->u8{o.width()}
fn main(){let mut e=empty();check(count(&mut e)==3);}
