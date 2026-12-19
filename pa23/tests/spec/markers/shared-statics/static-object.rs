trait Shape {
    fn sides(&self) -> u8;
}

struct Square;

impl Shape for Square {
    fn sides(&self) -> u8 {
        4
    }
}

static SHAPE: &dyn Shape = &Square;

fn main() {
    let _ = SHAPE.sides();
}
