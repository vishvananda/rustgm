enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
fn make(mut f:impl FnMut(u8)->Maybe<u8>)->impl Fn(u8)->u8{move|item|match f(item){Some(x)=>x,None=>7}}
