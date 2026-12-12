#![allow(dead_code,unused_variables)]
pub enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
pub fn make<T>(slice:&[T])->Maybe<&[T]>{Some(slice)}
pub fn probe<T>(slice:&[T])->Maybe<&[T]>{make(slice)}
fn main(){}

pub struct Key;
pub trait Pick<C:?Sized>{type Output:?Sized;fn get(self,slice:&C)->Maybe<&Self::Output>;}
impl<T>Pick<[T]>for Key{type Output=[T];fn get(self,slice:&[T])->Maybe<&Self::Output>{make(slice)}}
