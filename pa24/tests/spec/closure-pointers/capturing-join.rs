fn pick(flag:bool,k:u8)->u8{let f=if flag{|x:u8|x+k}else{|x:u8|x+2};f(1)}fn main(){let _=pick(true,1);}
