enum Maybe<T> {
    Just(T),
    Nothing,
}
#[derive(Clone, Copy)]
struct Values(u32);
#[derive(Clone, Copy)]
struct Features(Values);
trait GetFeature<T> {
    fn get_feature(&self) -> Maybe<T>;
}
impl GetFeature<()> for Values {
    fn get_feature(&self) -> Maybe<()> {
        Maybe::Just(())
    }
}
impl<A, B> GetFeature<(A, B)> for Values
where
    Values: GetFeature<A>,
    Values: GetFeature<B>,
{
    fn get_feature(&self) -> Maybe<(A, B)> {
        match (self.get_feature(), self.get_feature()) {
            (Maybe::Just(a), Maybe::Just(b)) => Maybe::Just((a, b)),
            _ => Maybe::Nothing,
        }
    }
}
impl<A, B, C> GetFeature<(A, B, C)> for Values
where
    Values: GetFeature<A>,
    Values: GetFeature<B>,
    Values: GetFeature<C>,
{
    fn get_feature(&self) -> Maybe<(A, B, C)> {
        match (self.get_feature(), self.get_feature(), self.get_feature()) {
            (Maybe::Just(a), Maybe::Just(b), Maybe::Just(c)) => Maybe::Just((a, b, c)),
            _ => Maybe::Nothing,
        }
    }
}
impl<F> GetFeature<F> for Features
where
    Values: GetFeature<F>,
{
    fn get_feature(&self) -> Maybe<F> {
        self.0.get_feature()
    }
}
#[derive(Clone, Copy)]
struct F0;
impl GetFeature<F0> for Values {
    fn get_feature(&self) -> Maybe<F0> {
        if self.0 & (1 << 0) != 0 {
            Maybe::Just(F0)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F1;
impl GetFeature<F1> for Values {
    fn get_feature(&self) -> Maybe<F1> {
        if self.0 & (1 << 1) != 0 {
            Maybe::Just(F1)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F2;
impl GetFeature<F2> for Values {
    fn get_feature(&self) -> Maybe<F2> {
        if self.0 & (1 << 2) != 0 {
            Maybe::Just(F2)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F3;
impl GetFeature<F3> for Values {
    fn get_feature(&self) -> Maybe<F3> {
        if self.0 & (1 << 3) != 0 {
            Maybe::Just(F3)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F4;
impl GetFeature<F4> for Values {
    fn get_feature(&self) -> Maybe<F4> {
        if self.0 & (1 << 4) != 0 {
            Maybe::Just(F4)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F5;
impl GetFeature<F5> for Values {
    fn get_feature(&self) -> Maybe<F5> {
        if self.0 & (1 << 5) != 0 {
            Maybe::Just(F5)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F6;
impl GetFeature<F6> for Values {
    fn get_feature(&self) -> Maybe<F6> {
        if self.0 & (1 << 6) != 0 {
            Maybe::Just(F6)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F7;
impl GetFeature<F7> for Values {
    fn get_feature(&self) -> Maybe<F7> {
        if self.0 & (1 << 7) != 0 {
            Maybe::Just(F7)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F8;
impl GetFeature<F8> for Values {
    fn get_feature(&self) -> Maybe<F8> {
        if self.0 & (1 << 8) != 0 {
            Maybe::Just(F8)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F9;
impl GetFeature<F9> for Values {
    fn get_feature(&self) -> Maybe<F9> {
        if self.0 & (1 << 9) != 0 {
            Maybe::Just(F9)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F10;
impl GetFeature<F10> for Values {
    fn get_feature(&self) -> Maybe<F10> {
        if self.0 & (1 << 10) != 0 {
            Maybe::Just(F10)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F11;
impl GetFeature<F11> for Values {
    fn get_feature(&self) -> Maybe<F11> {
        if self.0 & (1 << 11) != 0 {
            Maybe::Just(F11)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F12;
impl GetFeature<F12> for Values {
    fn get_feature(&self) -> Maybe<F12> {
        if self.0 & (1 << 12) != 0 {
            Maybe::Just(F12)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F13;
impl GetFeature<F13> for Values {
    fn get_feature(&self) -> Maybe<F13> {
        if self.0 & (1 << 13) != 0 {
            Maybe::Just(F13)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F14;
impl GetFeature<F14> for Values {
    fn get_feature(&self) -> Maybe<F14> {
        if self.0 & (1 << 14) != 0 {
            Maybe::Just(F14)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F15;
impl GetFeature<F15> for Values {
    fn get_feature(&self) -> Maybe<F15> {
        if self.0 & (1 << 15) != 0 {
            Maybe::Just(F15)
        } else {
            Maybe::Nothing
        }
    }
}
fn required(_: (F0, F1), optional: Maybe<F2>) -> u8 {
    match optional {
        Maybe::Just(_) => 1,
        Maybe::Nothing => 2,
    }
}
fn vector(_: (F1, F2, F3)) -> u8 {
    3
}
fn nested(_: (F0, (F3, F4))) -> u8 {
    4
}
fn select(features: Features) -> u8 {
    if let Maybe::Just(required_features) = features.get_feature() {
        return self::required(required_features, features.get_feature());
    }
    if let Maybe::Just(vector_features) = features.get_feature() {
        return vector(vector_features);
    }
    if let Maybe::Just(nested_features) = features.get_feature() {
        return nested(nested_features);
    }
    0
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    check(select(Features(Values(0b111))) == 1);
    check(select(Features(Values(0b011))) == 2);
    check(select(Features(Values(0b1110))) == 3);
    check(select(Features(Values(0b11001))) == 4);
    check(select(Features(Values(0))) == 0);
}
