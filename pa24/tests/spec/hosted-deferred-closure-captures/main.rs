use std::marker::PhantomData;

// 1. Deferred move closure capturing open generic ParseTo<digit0, ...> (winnow seq_struct_borrow)
trait Stream {
    type Slice;
    type Token;
}
trait StreamIsPartial {}
impl<'a> StreamIsPartial for &'a str {}
impl<'a> StreamIsPartial for &'a [u8] {}
trait AsChar {}
impl AsChar for char {}
impl AsChar for u8 {}
impl<'a> Stream for &'a str {
    type Slice = &'a str;
    type Token = char;
}
impl<'a> Stream for &'a [u8] {
    type Slice = &'a [u8];
    type Token = u8;
}
trait ParseSlice<T> {
    fn parse_slice(&self) -> Option<T>;
}
impl<T: core::str::FromStr> ParseSlice<T> for &str {
    fn parse_slice(&self) -> Option<T> {
        self.parse().ok()
    }
}
impl<T: core::str::FromStr> ParseSlice<T> for &[u8] {
    fn parse_slice(&self) -> Option<T> {
        core::str::from_utf8(self).ok().and_then(|s| s.parse().ok())
    }
}
trait ParserError<I> {
    fn err(i: &I) -> Self;
}
struct InputError<I>(PhantomData<I>);
impl<I> ParserError<I> for InputError<I> {
    fn err(_: &I) -> Self {
        Self(PhantomData)
    }
}
struct ParseTo<P, I, O, O2, E>(P, PhantomData<(I, O, O2, E)>);
trait Parser<I, O, E> {
    fn parse_next(&mut self, i: &mut I) -> Result<O, E>;
    fn parse_to<O2>(self) -> ParseTo<Self, I, O, O2, E>
    where
        Self: Sized,
        I: Stream,
        O: ParseSlice<O2>,
        E: ParserError<I>,
    {
        ParseTo(self, PhantomData)
    }
}
impl<I: Stream, O, E, F: FnMut(&mut I) -> Result<O, E>> Parser<I, O, E> for F {
    fn parse_next(&mut self, i: &mut I) -> Result<O, E> {
        self(i)
    }
}
impl<P: Parser<I, O, E>, I: Stream, O: ParseSlice<O2>, O2, E: ParserError<I>> Parser<I, O2, E>
    for ParseTo<P, I, O, O2, E>
{
    fn parse_next(&mut self, i: &mut I) -> Result<O2, E> {
        let o = self.0.parse_next(i)?;
        o.parse_slice().ok_or_else(|| E::err(i))
    }
}
impl<I: Stream, E: ParserError<I>> Parser<I, char, E> for char {
    fn parse_next(&mut self, _i: &mut I) -> Result<char, E> {
        Ok(*self)
    }
}
fn empty<I: Stream, E: ParserError<I>>(_i: &mut I) -> Result<(), E> {
    Ok(())
}
fn trace<I: Stream, O, E: ParserError<I>>(
    _name: &str,
    p: impl Parser<I, O, E>,
) -> impl Parser<I, O, E> {
    p
}
fn digit0<Input, Error>(i: &mut Input) -> Result<<Input as Stream>::Slice, Error>
where
    Input: StreamIsPartial + Stream,
    <Input as Stream>::Token: AsChar,
    Error: ParserError<Input>,
{
    let _ = i;
    Err(Error::err(i))
}

struct Point {
    x: u32,
    y: u32,
}

fn seq_parser<'i>(input: &mut &'i str) -> Result<Point, InputError<&'i str>> {
    let mut dec_uint = digit0.parse_to();
    trace("Point", move |input: &mut _| {
        let x = Parser::parse_next(&mut dec_uint, input)?;
        let _0 = Parser::parse_next(&mut ',', input)?;
        let y = Parser::parse_next(&mut dec_uint, input)?;
        let _1 = Parser::parse_next(&mut empty, input)?;
        Ok(Point { x, y })
    })
    .parse_next(input)
}

// 2. V1 & V4 deferred move closure with let-bound result and creator Region::Pending
struct SimpleParseTo<I, E>(PhantomData<(I, E)>);
trait SimpleParser<I, E> {
    fn next_item(&mut self, i: &mut I) -> Result<u32, E>;
}
impl<I, E> SimpleParser<I, E> for SimpleParseTo<I, E> {
    fn next_item(&mut self, _i: &mut I) -> Result<u32, E> {
        Ok(5)
    }
}
impl<I, E, F: FnMut(&mut I) -> Result<u32, E>> SimpleParser<I, E> for F {
    fn next_item(&mut self, i: &mut I) -> Result<u32, E> {
        self(i)
    }
}
fn make_simple<I, E>() -> SimpleParseTo<I, E> {
    SimpleParseTo(PhantomData)
}
fn v1_direct<'i>(input: &mut &'static str) -> Result<u32, &'i str> {
    let mut d = make_simple();
    (move |i: &mut _| SimpleParser::next_item(&mut d, i)).next_item(input)
}
fn v4_let_bound<'i>(input: &mut &'static str) -> Result<u32, &'i str> {
    let mut d = make_simple();
    let r = (move |i: &mut _| SimpleParser::next_item(&mut d, i)).next_item(input);
    r
}

// 3. Fixed projection head peeling Shape::Reference for closure parameter hints (generic-array)
trait ItemOf {
    type Item;
    fn first(self) -> Self::Item;
}
impl<'a, T> ItemOf for &'a [T; 1] {
    type Item = &'a T;
    fn first(self) -> &'a T {
        &self[0]
    }
}
impl<T> ItemOf for [T; 1] {
    type Item = T;
    fn first(self) -> T {
        let [v] = self;
        v
    }
}
fn zip_one<A: ItemOf, B: ItemOf, U, F: FnMut(A::Item, B::Item) -> U>(a: A, b: B, mut f: F) -> U {
    f(a.first(), b.first())
}

// 4. Nested move closure capturing supertrait-Copy value (itertools)
trait SuperCopy: Copy {
    fn bump(self) -> i32;
}
impl SuperCopy for i32 {
    fn bump(self) -> i32 {
        self + 1
    }
}
fn nested_supertrait_copy<T: SuperCopy>(x: T) -> i32 {
    let outer = move || {
        let inner = move || x.bump();
        inner() + x.bump()
    };
    outer()
}

// 5. Deferred closure with nested Aggregate/Opaque caller-scope result (winnow flat_map)
struct Repeat<P, I, O, E>(P, usize, PhantomData<(I, O, E)>);
impl<P: Parser<I, O, E>, I: Stream, O, E> Parser<I, usize, E> for Repeat<P, I, O, E> {
    fn parse_next(&mut self, _i: &mut I) -> Result<usize, E> {
        Ok(self.1)
    }
}
fn repeat_n<I: Stream, O, E, P: Parser<I, O, E>>(n: usize, p: P) -> Repeat<P, I, O, E> {
    Repeat(p, n, PhantomData)
}
fn leaf_parser<I: Stream, E: ParserError<I>>() -> impl Parser<I, u16, E> {
    |_i: &mut I| Ok(1u16)
}
fn flat_map_nested<'i>(input: &mut &'i str) -> Result<usize, InputError<&'i str>> {
    let mut make = |num: u8| repeat_n(num as usize, leaf_parser());
    make(3).parse_next(input)
}

// 6. Inner closure filling an enclosing closure's captured Option<Result<_, &'static str>>
// must not freshen 'static into a child-closure-local region variable.
fn run_lazy_capture(mut f: impl FnMut(u32) -> Result<u32, &'static str>) -> Result<u32, &'static str> {
    f(7)
}
fn lazy_capture_lookup(seed: u32) -> Result<u32, &'static str> {
    let mut cache = None;
    run_lazy_capture(|k| {
        let map = cache
            .get_or_insert_with(|| Ok::<_, &'static str>(vec![(7u32, seed + 1)]))
            .as_ref()
            .map_err(|&msg| msg)?;
        map.iter()
            .find_map(|&(id, val)| (id == k).then_some(val))
            .ok_or("missing")
    })
}

#[cfg(escape_local)]
fn escape_local_borrow() -> &'static str {
    let local = String::from("temp");
    let f = move |s: &str| {
        let _ = s;
        local.as_str()
    };
    f("x")
}

fn main() {
    let mut src = "1,2";
    let seq_is_err = seq_parser(&mut src).is_err();
    let mut s1 = "a";
    let r_v1 = v1_direct(&mut s1).unwrap();
    let r_v4 = v4_let_bound(&mut s1).unwrap();
    let a = [10];
    let b = [32];
    let zipped = zip_one(&a, b, |l, r| l + r);
    let nested = nested_supertrait_copy(4);
    let mut s2 = "abc";
    let fm = flat_map_nested(&mut s2).ok().unwrap();
    let lazy = lazy_capture_lookup(8).unwrap();

    println!(
        "{} {} {} {} {} {} {}",
        seq_is_err, r_v1, r_v4, zipped, nested, fm, lazy
    );
}
