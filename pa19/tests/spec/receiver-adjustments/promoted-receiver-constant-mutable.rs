trait View{fn view(&mut self)->&mut [u8];}impl View for [u8;2]{fn view(&mut self)->&mut [u8]{self}}
fn two<'a>()->&'a mut [u8]{[1,2].view()}
fn main(){let _=two();}
