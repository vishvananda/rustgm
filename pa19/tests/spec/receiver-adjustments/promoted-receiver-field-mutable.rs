struct Pair{a:[u8;0],b:u8}
trait View{fn view(&mut self)->&mut [u8];}impl View for [u8;0]{fn view(&mut self)->&mut [u8]{self}}
fn none<'a>()->&'a mut [u8]{Pair{a:[],b:1}.a.view()}
fn main(){let p=Pair{a:[],b:2};let _=p.a;let _=p.b;let _=none();}
