fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(PartialEq, Eq)]
struct P(u8);

#[derive(PartialEq, Eq)]
struct Pair {
    left: P,
    right: u8,
}

#[derive(PartialEq, Eq)]
enum Shape {
    Empty,
    Tagged(u8),
    Point { x: u8, y: u8 },
}

const ONE: P = P(1);
const PAIR: Pair = Pair { left: ONE, right: 2 };
const TAGGED: Shape = Shape::Tagged(3);
const POINT: Shape = Shape::Point { x: 4, y: 5 };
const EMPTY: Shape = Shape::Empty;
const TUPLE: (u8, bool) = (6, true);
const ARRAY: [u8; 3] = [7, 8, 9];
const REFERENCE: &P = &P(10);

const fn product(p: P) -> u8 {
    match p {
        ONE => 1,
        _ => 2,
    }
}

// The constant also appears nested in a struct pattern.
const fn nested(p: Pair) -> u8 {
    match p {
        PAIR => 1,
        Pair { left: ONE, .. } => 2,
        _ => 3,
    }
}

const fn variant(s: Shape) -> u8 {
    match s {
        TAGGED => 1,
        POINT => 2,
        EMPTY => 3,
        Shape::Tagged(_) => 4,
        Shape::Point { .. } => 5,
    }
}

const fn tuple(t: (u8, bool)) -> u8 {
    match t {
        TUPLE => 1,
        (6, _) => 2,
        _ => 3,
    }
}

const fn array(a: [u8; 3]) -> u8 {
    match a {
        ARRAY => 1,
        [7, ..] => 2,
        _ => 3,
    }
}

const fn reference(p: &P) -> u8 {
    match p {
        REFERENCE => 1,
        _ => 2,
    }
}

// Each constant item evaluates the const functions above, so its value
// depends on which arm matches.
const PRODUCTS: [u8; 2] = [product(P(1)), product(P(5))];
const NESTED: [u8; 3] = [
    nested(Pair { left: P(1), right: 2 }),
    nested(Pair { left: P(1), right: 9 }),
    nested(Pair { left: P(5), right: 2 }),
];
const VARIANTS: [u8; 5] = [
    variant(Shape::Tagged(3)),
    variant(Shape::Point { x: 4, y: 5 }),
    variant(Shape::Empty),
    variant(Shape::Tagged(9)),
    variant(Shape::Point { x: 4, y: 6 }),
];
const TUPLES: [u8; 3] = [tuple((6, true)), tuple((6, false)), tuple((7, true))];
const ARRAYS: [u8; 3] = [array([7, 8, 9]), array([7, 8, 0]), array([0, 8, 9])];
const REFERENCES: [u8; 2] = [reference(&P(10)), reference(&P(11))];

fn main() {
    check(PRODUCTS[0] == 1 && PRODUCTS[1] == 2);
    check(NESTED[0] == 1 && NESTED[1] == 2 && NESTED[2] == 3);
    check(VARIANTS[0] == 1 && VARIANTS[1] == 2 && VARIANTS[2] == 3);
    check(VARIANTS[3] == 4 && VARIANTS[4] == 5);
    check(TUPLES[0] == 1 && TUPLES[1] == 2 && TUPLES[2] == 3);
    check(ARRAYS[0] == 1 && ARRAYS[1] == 2 && ARRAYS[2] == 3);
    check(REFERENCES[0] == 1 && REFERENCES[1] == 2);
    // The same calls at runtime agree.
    check(product(P(1)) == 1 && product(P(5)) == 2);
    check(nested(Pair { left: P(1), right: 2 }) == 1);
    check(nested(Pair { left: P(1), right: 9 }) == 2);
    check(nested(Pair { left: P(5), right: 2 }) == 3);
    check(variant(Shape::Tagged(3)) == 1 && variant(Shape::Point { x: 4, y: 5 }) == 2);
    check(variant(Shape::Empty) == 3 && variant(Shape::Tagged(9)) == 4);
    check(variant(Shape::Point { x: 4, y: 6 }) == 5);
    check(tuple((6, true)) == 1 && tuple((6, false)) == 2 && tuple((7, true)) == 3);
    check(array([7, 8, 9]) == 1 && array([7, 8, 0]) == 2 && array([0, 8, 9]) == 3);
    check(reference(&P(10)) == 1 && reference(&P(11)) == 2);
}
