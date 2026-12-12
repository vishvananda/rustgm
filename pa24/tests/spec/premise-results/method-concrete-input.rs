enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Make:Sized{fn make(seed:u8)->Maybe<Self>;}
impl Make for i64{fn make(seed:u8)->Maybe<i64>{Some(seed as i64*10)}}
impl Make for u8{fn make(seed:u8)->Maybe<u8>{Some(seed)}}
trait Gather<T>{fn gather<S:Source<Item=T>>(s:S)->Self;}
struct Total(i64);
impl Gather<i64> for Total{fn gather<S:Source<Item=i64>>(mut s:S)->Total{let mut t=0;while let Some(x)=s.next(){t+=x;}Total(t)}}
struct Counter(u8);
impl Source for Counter{type Item=u8;fn next(&mut self)->Maybe<u8>{if self.0==3{None}else{self.0+=1;Some(self.0)}}}
struct FilterMap<I,F>(I,F);
impl<B,I:Source<Item=u8>,F:FnMut(u8)->Maybe<B>> Source for FilterMap<I,F>{type Item=B;fn next(&mut self)->Maybe<B>{while let Some(x)=self.0.next(){if let Some(y)=(self.1)(x){return Some(y);}}None}}
trait Source{type Item;fn next(&mut self)->Maybe<Self::Item>;
fn filter_map<B,F:FnMut(Self::Item)->Maybe<B>>(self,f:F)->FilterMap<Self,F> where Self:Sized{FilterMap(self,f)}
fn gather<T:Gather<Self::Item>>(self)->T where Self:Sized{T::gather(self)}}
fn main(){let t:Total=Counter(0).filter_map(|a|Make::make(a)).gather();check(t.0==60);}
