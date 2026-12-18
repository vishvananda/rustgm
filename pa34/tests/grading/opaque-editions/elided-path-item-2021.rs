trait Source{type Item;fn get(&self)->Self::Item;}
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Borrowed<'a>(&'a u8);
impl<'a> Source for Borrowed<'a>{type Item=Borrowed<'a>;fn get(&self)->Borrowed<'a>{Borrowed(self.0)}}
struct Holder{value:u8}
impl Holder{fn source(&self)->impl Source<Item=Borrowed>{Borrowed(&self.value)}}
fn main(){let h=Holder{value:7};check(*h.source().get().0==7);}
