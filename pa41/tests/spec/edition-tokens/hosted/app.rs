use legacy15::Item;
use legacy18::Shape;

struct Local(u8);
impl Shape for Local {
    fn measure(&self) -> u8 { self.0 }
}
legacy18::shape_reader!(read_old_shape);

fn main() {
    let values = [Item(11), Item(13)];
    let mut borrowed = 0;
    for item in legacy18::legacy_iter!(values) {
        let item: &Item = item;
        borrowed += item.0;
    }
    let mut owned = 0;
    for item in IntoIterator::into_iter(values) {
        let item: Item = item;
        owned += item.0;
    }
    let shape = Local(42);
    let old_expr = legacy18::select_legacy_expression!(const { 1 });
    let new_expr = modern24::select_modern_expression!(const { 1 });
    println!("{} {} {} {} {borrowed} {owned} {} {old_expr} {new_expr}",
             legacy15::run(), legacy18::run(), modern21::run(), modern24::run(),
             read_old_shape(&shape).measure());
    println!("{} {} {} {} / {} {}",
             legacy15::capture_scope(), legacy18::capture_scope(),
             modern21::capture_scope(), modern24::capture_scope(),
             modern21::temporary_scope(), modern24::temporary_scope());
}
