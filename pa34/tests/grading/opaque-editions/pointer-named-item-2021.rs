trait Source{type Item;fn get(&self)->Self::Item;}
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Borrowed<'a>(&'a u8);
fn first(x:&u8)->u8{*x}
impl<'a> Source for Borrowed<'a>{type Item=fn(&'a u8)->u8;fn get(&self)->fn(&'a u8)->u8{first}}
fn source<'a>(x:&'a u8)->impl Source<Item=fn(&'a u8)->u8>{Borrowed(x)}
fn main(){let x=7u8;check((source(&x).get())(&x)==7);}
