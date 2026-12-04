struct D<'a>(&'a u8);impl<'a> D<'a>{fn c(&'a self)->&'a u8{self.0}fn h<'s>(&'s self)->&'a u8{self.c()}}fn main(){}
