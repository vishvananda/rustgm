fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Seq<'de>{type Error;}
trait Convert<E>{fn go(self)->u8;}
struct D<'de,A>(&'de A);
impl<'de,A:Seq<'de>> Convert<A::Error> for D<'de,A>{fn go(self)->u8{8}}
fn call<'de,A:Seq<'de>>(d:D<'de,A>)->u8{<D<'de,A> as Convert<A::Error>>::go(d)}
struct S;impl<'de> Seq<'de> for S{type Error=u16;}
fn main(){let s=S;check(call(D(&s))==8);}
