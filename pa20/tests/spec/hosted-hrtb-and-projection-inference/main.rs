use std::marker::PhantomData;

// 1. HRTB reference projection contract (plotters)
trait RefItem {
    type Item;
    fn item(self) -> Self::Item;
}

impl<'a> RefItem for &'a Vec<i32> {
    type Item = &'a [i32];
    fn item(self) -> &'a [i32] {
        self.as_slice()
    }
}

fn sum_first<T>(v: &T) -> i32
where
    for<'a> &'a T: RefItem<Item = &'a [i32]>,
{
    v.item().iter().copied().sum()
}

// 2. Speculative impl rewind safety on ClosedProjections (toml_edit)
trait SpecTag {
    type Out;
}
trait MarkerA {}
trait MarkerB {}
struct OnlyB;
impl MarkerB for OnlyB {}
struct WrapA<T>(T);
struct WrapB<T>(T);

impl<T: MarkerA> SpecTag for WrapA<T> {
    type Out = u8;
}
impl<T: MarkerB> SpecTag for WrapB<T> {
    type Out = u32;
}

trait Choose {
    type Val;
    fn val(&self) -> Self::Val;
}
impl<T: SpecTag<Out = u8>> Choose for (T, u8) {
    type Val = u8;
    fn val(&self) -> u8 {
        1
    }
}
impl<T: SpecTag<Out = u32>> Choose for (T, u32) {
    type Val = u32;
    fn val(&self) -> u32 {
        2
    }
}

// 3. Qualified projection lifetime elision (icu_provider-1.5)
trait AssocRef {
    type Out;
}
impl<'a> AssocRef for &'a str {
    type Out = &'a [u8];
}

fn elided_qualified(x: &str) -> <&str as AssocRef>::Out {
    x.as_bytes()
}

// 4. Post-default projection pause (itertools assert_equal combinations)
struct Comb<I>(PhantomData<I>);
impl<I: Iterator> Iterator for Comb<I> {
    type Item = Vec<I::Item>;
    fn next(&mut self) -> Option<Self::Item> {
        None
    }
}
fn comb<I: Iterator>(_: I) -> Comb<I> {
    Comb(PhantomData)
}
fn assert_equal<I, J>(_a: I, _b: J) -> usize
where
    I: IntoIterator,
    J: IntoIterator,
    I::Item: PartialEq<J::Item>,
{
    1
}

// 5. Open-LHS projection preview with concrete RHS + Partial borrowed dispatch (winnow)
trait ByteStream {
    type Token;
}
impl<'a, T> ByteStream for &'a [T] {
    type Token = T;
}
struct Partial<I>(I);
impl<I: ByteStream> ByteStream for Partial<I> {
    type Token = I::Token;
}
fn check_u8_stream<I: ByteStream<Token = u8>>(_input: I) -> usize {
    7
}

trait PeekParser<I> {
    fn parse_peek(&mut self, input: I) -> usize;
}
impl<I, F: FnMut(&mut I) -> usize> PeekParser<I> for F {
    fn parse_peek(&mut self, mut input: I) -> usize {
        self(&mut input)
    }
}
fn take_line<'i>(input: &mut Partial<&'i [u8]>) -> usize {
    input.0.len()
}

// 6. Single-projection premise & blanket-impl assumption normalization (base64 / futures-0.1)
trait Base {
    type Out;
}
impl Base for i32 {
    type Out = i32;
}
trait Blanket: Base {}
impl<T: Base> Blanket for T {}

fn use_blanket<T: Blanket<Out = i32>>(x: T::Out) -> i32 {
    x + 1
}

trait MiniFuture {
    type Item;
}
trait IntoMiniFuture {
    type Future: MiniFuture<Item = Self::Item>;
    type Item;
}
impl<F: MiniFuture> IntoMiniFuture for F {
    type Future = F;
    type Item = F::Item;
}
trait Tag {
    fn tag(&self) -> u32;
}
struct ChainPair<A, B>(A, B);
impl<A: Tag, B: Tag> Tag for ChainPair<A, B> {
    fn tag(&self) -> u32 {
        self.0.tag() + self.1.tag()
    }
}
struct Flatten<A: MiniFuture>
where
    A::Item: IntoMiniFuture,
{
    state: ChainPair<A, <A::Item as IntoMiniFuture>::Future>,
}
impl<A> Tag for Flatten<A>
where
    A: MiniFuture + Tag,
    A::Item: IntoMiniFuture,
    <<A as IntoMiniFuture>::Item as IntoMiniFuture>::Future: Tag,
{
    fn tag(&self) -> u32 {
        self.state.tag()
    }
}
struct LeafFut(u32);
impl MiniFuture for LeafFut {
    type Item = u32;
}
impl Tag for LeafFut {
    fn tag(&self) -> u32 {
        self.0
    }
}
struct OuterFut(u32);
impl MiniFuture for OuterFut {
    type Item = LeafFut;
}
impl Tag for OuterFut {
    fn tag(&self) -> u32 {
        self.0
    }
}

// 10. Normalizing an assumed associated-type equality on a projected receiver
// inside a method signature must lift the caller's lifetime past the method
// signature binder (serde_core EnumAccess::variant()? -> VariantAccess::unit_variant()).
trait SubAccess<'de>: Sized {
    type Error;
    fn finish(self) -> Result<u32, Self::Error>;
}
trait TopAccess<'de>: Sized {
    type Error;
    type Sub: SubAccess<'de, Error = Self::Error>;
    fn open<V: Default>(self) -> Result<(V, Self::Sub), Self::Error>;
}
struct SimpleSub(u32);
impl<'de> SubAccess<'de> for SimpleSub {
    type Error = &'de str;
    fn finish(self) -> Result<u32, Self::Error> {
        Ok(self.0)
    }
}
struct SimpleTop(u32);
impl<'de> TopAccess<'de> for SimpleTop {
    type Error = &'de str;
    type Sub = SimpleSub;
    fn open<V: Default>(self) -> Result<(V, Self::Sub), Self::Error> {
        Ok((V::default(), SimpleSub(self.0)))
    }
}
fn open_and_finish<'de, A: TopAccess<'de>>(top: A) -> Result<u32, A::Error>
where
    (): Sized,
{
    let (_k, sub) = top.open::<()>()?;
    sub.finish()
}

#[cfg(unsatisfied_proj)]
fn bad_stream() -> usize {
    check_u8_stream(&[1u16][..])
}

fn main() {
    let v = vec![10, 20, 12];
    let s = sum_first(&v);
    let chosen = (WrapB(OnlyB), 0u32).val();
    let bytes = elided_qualified("abc");
    let _ = (1..3).next();
    let eq = assert_equal(comb(0..0), <Vec<Vec<_>>>::new());
    let st1 = check_u8_stream(&[0x00][..]);
    let st2 = check_u8_stream(Partial(&[0x01][..]));
    let line_len = take_line.parse_peek(Partial(b"abc\r\n"));
    let mut buf = Vec::new();
    buf.resize(4, 0u8);
    let b = use_blanket::<i32>(41);
    let flat = Flatten {
        state: ChainPair(OuterFut(3), LeafFut(6)),
    };
    let top_res = open_and_finish(SimpleTop(11)).unwrap_or(0);

    println!(
        "{} {} {} {} {} {} {} {} {} {} {}",
        s,
        chosen,
        bytes.len(),
        eq,
        st1,
        st2,
        line_len,
        buf.len(),
        b,
        flat.tag(),
        top_res
    );
}
