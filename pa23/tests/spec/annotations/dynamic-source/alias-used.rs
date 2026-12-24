pub trait T:Sized{}pub type Alias=dyn T;fn check(_:&Alias){}fn main(){}
