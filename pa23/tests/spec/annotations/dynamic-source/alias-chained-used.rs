pub trait T:Sized{}pub type A=dyn T;pub type B=A;fn check(_:&B){}fn main(){}
