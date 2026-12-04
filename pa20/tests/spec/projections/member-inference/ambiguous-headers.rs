fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Opt<X>{Some(X),None}
trait Width{fn width()->u8;}impl Width for u8{fn width()->u8{1}}impl Width for u16{fn width()->u8{2}}impl<'b> Width for &'b u16{fn width()->u8{3}}
trait It{type Item;fn next(&mut self)->Opt<Self::Item>;fn width(&self)->u8;}
struct E<X>(Opt<X>);
fn empty<X>()->E<X>{E(Opt::None)}
impl It for E<u8>{type Item=u8;fn next(&mut self)->Opt<u8>{Opt::None}fn width(&self)->u8{1}}
impl It for E<u16>{type Item=u16;fn next(&mut self)->Opt<u16>{Opt::None}fn width(&self)->u8{2}}
trait Tr<X>{fn n(&self)->u8;}
impl<X,I:It<Item=X>> Tr<X> for I{fn n(&self)->u8{self.width()}}
fn need<T:Tr<u16>>(t:T)->u8{t.n()}
fn main(){check(need(empty())==2);}
