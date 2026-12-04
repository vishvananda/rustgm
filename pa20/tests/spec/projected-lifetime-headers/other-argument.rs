fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Seq<'de>{type Error;}
trait Convert<'de,E>{fn go(self)->u8;}
struct D<A>(A);
impl<'de,A:Seq<'de>> Convert<'de,A::Error> for D<A>{fn go(self)->u8{7}}
fn call<'de,A:Seq<'de>>(d:D<A>)->u8{<D<A> as Convert<'de,u8>>::go(d)}
fn main(){}
