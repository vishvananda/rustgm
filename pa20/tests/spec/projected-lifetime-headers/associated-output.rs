fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Seq<'de>{type Error;}
trait Convert<'de,E>{type Out;fn out(self)->Self::Out;}
struct D<A>(A);
impl<'de,A:Seq<'de>> Convert<'de,A::Error> for D<A>{type Out=u8;fn out(self)->u8{9}}
fn call<'de,A:Seq<'de>>(d:D<A>)-><D<A> as Convert<'de,A::Error>>::Out{d.out()}
struct S;impl<'de> Seq<'de> for S{type Error=u16;}
fn main(){let value:u8=call(D(S));check(value==9);}
