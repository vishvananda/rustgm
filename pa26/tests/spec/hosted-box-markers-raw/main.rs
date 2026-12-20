use std::any::Any;
use std::marker::PhantomData;

struct Left<T>(PhantomData<T>);
struct Right<T>(PhantomData<T>);
unsafe impl<T: Send> Send for Left<T> {}
unsafe impl<T: Send> Send for Right<T> {}
unsafe impl<T: Sync> Sync for Left<T> {}
unsafe impl<T: Sync> Sync for Right<T> {}

struct Layer0(*const u8);
struct Layer1(Left<Layer0>, Right<Layer0>);
struct Layer2(Left<Layer1>, Right<Layer1>);
struct Layer3(Left<Layer2>, Right<Layer2>);
struct Layer4(Left<Layer3>, Right<Layer3>);
struct Layer5(Left<Layer4>, Right<Layer4>);
struct Layer6(Left<Layer5>, Right<Layer5>);
struct Layer7(Left<Layer6>, Right<Layer6>);
struct Layer8(Left<Layer7>, Right<Layer7>);
struct Layer9(Left<Layer8>, Right<Layer8>);
struct Layer10(Left<Layer9>, Right<Layer9>);
struct Layer11(Left<Layer10>, Right<Layer10>);
struct Layer12(Left<Layer11>, Right<Layer11>);
struct Layer13(Left<Layer12>, Right<Layer12>);
struct Layer14(Left<Layer13>, Right<Layer13>);
struct Layer15(Left<Layer14>, Right<Layer14>);
struct Layer16(Left<Layer15>, Right<Layer15>);
struct Layer17(Left<Layer16>, Right<Layer16>);
struct Layer18(Left<Layer17>, Right<Layer17>);
struct Layer19(Left<Layer18>, Right<Layer18>);
struct Layer20(Left<Layer19>, Right<Layer19>);

fn main() {
    let top = Layer20(Left(PhantomData), Right(PhantomData));
    let item = Box::new(top) as Box<dyn Any + Send + Sync>;
    assert!(item.is::<Layer20>());
}
