fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Seq<'de>{type Error;}
trait Decoder<'de>{type Error;fn code(&self)->u8;}
trait IntoDecoder<'de,E>{type Decoder:Decoder<'de,Error=E>;fn into_decoder(self)->Self::Decoder;}
struct D<A>(A);
impl<'de,A:Seq<'de>> Decoder<'de> for D<A>{type Error=A::Error;fn code(&self)->u8{10}}
impl<'de,A:Seq<'de>> IntoDecoder<'de,A::Error> for D<A>{type Decoder=Self;fn into_decoder(self)->Self{self}}
fn decode<'de,E,T:IntoDecoder<'de,E>>(value:T)->u8{value.into_decoder().code()}
struct S;impl<'de> Seq<'de> for S{type Error=u16;}
fn main(){check(decode::<u16,_>(D(S))==10);}
