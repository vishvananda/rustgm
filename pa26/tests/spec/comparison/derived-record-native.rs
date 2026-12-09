fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
#[derive(PartialEq, Eq)]
struct Inner(u8);

#[derive(PartialEq, Eq)]
struct Record {
    left: Inner,
    right: u16,
}

fn marker<T: Eq>() {}

fn pair(left: u8, right: u16) -> Record {
    Record { left: Inner(left), right }
}

fn main() {
    marker::<Record>();
    check(pair(2, 5) == pair(2, 5));
    check(pair(2, 5) != pair(3, 5));
    check(pair(2, 5) != pair(2, 7));
}
