struct D<'a>(&'a u8);impl<'a> D<'a>{fn c(&'a mut self){}fn h(&mut self){self.c()}}fn main(){}
