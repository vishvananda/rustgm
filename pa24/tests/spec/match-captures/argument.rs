enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
fn make()->impl Fn(Maybe<u8>)->u8{|item|match item{Some(x)=>x,None=>7}}
