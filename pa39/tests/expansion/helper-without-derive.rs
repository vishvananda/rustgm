//! A derive's helper attribute is inert only inside an item that derive
//! expands; elsewhere it names no attribute.
#[describe(point)]
struct Point;
