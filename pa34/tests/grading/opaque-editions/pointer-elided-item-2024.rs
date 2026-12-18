trait Source{type Item;fn get(&self)->Self::Item;}
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Borrowed<'a>(&'a u8);
fn pick(x:&u8)->&u8{x}
impl<'a> Source for Borrowed<'a>{type Item=fn(&u8)->&u8;fn get(&self)->fn(&u8)->&u8{pick}}
struct Holder{value:u8}
impl Holder{fn source(&self)->impl Source<Item=fn(&u8)->&u8>{Borrowed(&self.value)}}
fn main(){let h=Holder{value:7};let x=9u8;check(*(h.source().get())(&x)==9);}
