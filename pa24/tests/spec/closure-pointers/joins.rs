fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
fn add(x:u8)->u8{x+3}
fn digit(base:u8,b:u8)->bool{let valid=match base{2=>|b|match b{b'0'|b'1'=>true,_=>false},8=>|b|match b{b'0'..=b'7'=>true,_=>false},_=>|b|match b{b'0'..=b'9'=>true,_=>false}};valid(b)}
fn pick(flag:bool)->u8{let f=if flag{|x:u8|x+1}else{|x:u8|x+2};let g=if flag{|x:u8|x*2}else{add};let p:fn(u8)->u8=add;let h=match flag{true=>p,false=>|x:u8|x+9};f(1)+g(1)+h(1)}
fn main(){check(digit(2,b'1'));check(!digit(2,b'2'));check(digit(8,b'7'));check(!digit(10,b'a'));check(pick(true)==8);check(pick(false)==17);let a=[|x:u8|x+1,|x:u8|x+2];let b=[add,|x:u8|x*2];check(a[0](1)+a[1](1)==5);check(b[0](1)+b[1](1)==6);}
