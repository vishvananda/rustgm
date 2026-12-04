fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Res<T,E>{Ok(T),Err(E)}
struct Er;
type R<T>=Res<T,Er>;
pub struct Buf<'a>{v:&'a u8}
pub type Stream<'a>=&'a Buf<'a>;
pub trait Parser:Sized{type Output;fn run(self)->R<Self::Output>;}
impl<F,T> Parser for F where F:FnOnce(Stream)->R<T>{type Output=T;fn run(self)->R<T>{let v=6;let b=Buf{v:&v};self(&b)}}
pub struct Attr;
impl Attr{pub fn parse_with<F:Parser>(&self,parser:F)->R<F::Output>{parser.run()}}
fn main(){let attrs=[Attr,Attr];let mut seen=0;for attr in &attrs{let r=attr.parse_with(|input:Stream|{seen+=*input.v;Res::Ok(())});check(match r{Res::Ok(())=>true,Res::Err(_)=>false});}check(seen==12);}
