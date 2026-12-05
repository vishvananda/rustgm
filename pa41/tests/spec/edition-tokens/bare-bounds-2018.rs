pub trait Shape {}
pub type Object<'a> = &'a (Shape + Send + 'a);
pub type HigherRanked = for<'a> Fn(&'a u8);
