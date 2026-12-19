trait View{fn view(&mut self)->&mut [u8];}impl View for [u8;1]{fn view(&mut self)->&mut [u8]{self}}
fn one<'a>(x:u8)->&'a mut [u8]{[x].view()}
fn main(){let _=one(1);}
