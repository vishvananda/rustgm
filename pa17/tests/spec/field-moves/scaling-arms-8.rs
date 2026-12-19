fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct D<'a>(&'a mut u32);impl Drop for D<'_>{fn drop(&mut self){*self.0+=1;}}
enum Flow<'a>{Go(D<'a>),Stop(D<'a>)}
fn step<'a>(d:D<'a>,k:u32)->Flow<'a>{if k%2==0{Flow::Go(d)}else{Flow::Stop(d)}}
enum T{V0,V1,V2,V3,V4,V5,V6,V7}
fn visit<'a>(pair:(T,D<'a>),flip:bool)->u32{match pair{(T::V0,d)=>match step(d,0){Flow::Go(x)=>{if flip{let _y=x;}0}Flow::Stop(x)=>{let _y=x;8+0}}(T::V1,d)=>match step(d,1){Flow::Go(x)=>{if flip{let _y=x;}1}Flow::Stop(x)=>{let _y=x;8+1}}(T::V2,d)=>match step(d,2){Flow::Go(x)=>{if flip{let _y=x;}2}Flow::Stop(x)=>{let _y=x;8+2}}(T::V3,d)=>match step(d,3){Flow::Go(x)=>{if flip{let _y=x;}3}Flow::Stop(x)=>{let _y=x;8+3}}(T::V4,d)=>match step(d,4){Flow::Go(x)=>{if flip{let _y=x;}4}Flow::Stop(x)=>{let _y=x;8+4}}(T::V5,d)=>match step(d,5){Flow::Go(x)=>{if flip{let _y=x;}5}Flow::Stop(x)=>{let _y=x;8+5}}(T::V6,d)=>match step(d,6){Flow::Go(x)=>{if flip{let _y=x;}6}Flow::Stop(x)=>{let _y=x;8+6}}(T::V7,d)=>match step(d,7){Flow::Go(x)=>{if flip{let _y=x;}7}Flow::Stop(x)=>{let _y=x;8+7}}}}
fn tag(k:u32)->T{match k{0=>T::V0,1=>T::V1,2=>T::V2,3=>T::V3,4=>T::V4,5=>T::V5,6=>T::V6,7=>T::V7,_=>T::V0}}
fn main(){let mut k=0;while k<8{let mut n=0;let r=visit((tag(k),D(&mut n)),k%3==0);check(n==1);check(r==if k%2==0{k}else{8+k});k+=1;}}
