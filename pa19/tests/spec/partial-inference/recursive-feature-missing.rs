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
fn probe(features: Features) -> u8 {
    let found: Maybe<(F0, u8)> = features.get_feature();
    match found {
        Maybe::Just(_) => 1,
        Maybe::Nothing => 0,
    }
}
fn main() {
    let _ = probe(Features(Values(1)));
}
