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
#[derive(Clone, Copy)]
struct F16;
impl GetFeature<F16> for Values {
    fn get_feature(&self) -> Maybe<F16> {
        if self.0 & (1 << 16) != 0 {
            Maybe::Just(F16)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F17;
impl GetFeature<F17> for Values {
    fn get_feature(&self) -> Maybe<F17> {
        if self.0 & (1 << 17) != 0 {
            Maybe::Just(F17)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F18;
impl GetFeature<F18> for Values {
    fn get_feature(&self) -> Maybe<F18> {
        if self.0 & (1 << 18) != 0 {
            Maybe::Just(F18)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F19;
impl GetFeature<F19> for Values {
    fn get_feature(&self) -> Maybe<F19> {
        if self.0 & (1 << 19) != 0 {
            Maybe::Just(F19)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F20;
impl GetFeature<F20> for Values {
    fn get_feature(&self) -> Maybe<F20> {
        if self.0 & (1 << 20) != 0 {
            Maybe::Just(F20)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F21;
impl GetFeature<F21> for Values {
    fn get_feature(&self) -> Maybe<F21> {
        if self.0 & (1 << 21) != 0 {
            Maybe::Just(F21)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F22;
impl GetFeature<F22> for Values {
    fn get_feature(&self) -> Maybe<F22> {
        if self.0 & (1 << 22) != 0 {
            Maybe::Just(F22)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F23;
impl GetFeature<F23> for Values {
    fn get_feature(&self) -> Maybe<F23> {
        if self.0 & (1 << 23) != 0 {
            Maybe::Just(F23)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F24;
impl GetFeature<F24> for Values {
    fn get_feature(&self) -> Maybe<F24> {
        if self.0 & (1 << 24) != 0 {
            Maybe::Just(F24)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F25;
impl GetFeature<F25> for Values {
    fn get_feature(&self) -> Maybe<F25> {
        if self.0 & (1 << 25) != 0 {
            Maybe::Just(F25)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F26;
impl GetFeature<F26> for Values {
    fn get_feature(&self) -> Maybe<F26> {
        if self.0 & (1 << 26) != 0 {
            Maybe::Just(F26)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F27;
impl GetFeature<F27> for Values {
    fn get_feature(&self) -> Maybe<F27> {
        if self.0 & (1 << 27) != 0 {
            Maybe::Just(F27)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F28;
impl GetFeature<F28> for Values {
    fn get_feature(&self) -> Maybe<F28> {
        if self.0 & (1 << 28) != 0 {
            Maybe::Just(F28)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F29;
impl GetFeature<F29> for Values {
    fn get_feature(&self) -> Maybe<F29> {
        if self.0 & (1 << 29) != 0 {
            Maybe::Just(F29)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F30;
impl GetFeature<F30> for Values {
    fn get_feature(&self) -> Maybe<F30> {
        if self.0 & (1 << 30) != 0 {
            Maybe::Just(F30)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F31;
impl GetFeature<F31> for Values {
    fn get_feature(&self) -> Maybe<F31> {
        if self.0 & (1 << 31) != 0 {
            Maybe::Just(F31)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F32;
impl GetFeature<F32> for Values {
    fn get_feature(&self) -> Maybe<F32> {
        if self.0 & (1 << 0) != 0 {
            Maybe::Just(F32)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F33;
impl GetFeature<F33> for Values {
    fn get_feature(&self) -> Maybe<F33> {
        if self.0 & (1 << 1) != 0 {
            Maybe::Just(F33)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F34;
impl GetFeature<F34> for Values {
    fn get_feature(&self) -> Maybe<F34> {
        if self.0 & (1 << 2) != 0 {
            Maybe::Just(F34)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F35;
impl GetFeature<F35> for Values {
    fn get_feature(&self) -> Maybe<F35> {
        if self.0 & (1 << 3) != 0 {
            Maybe::Just(F35)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F36;
impl GetFeature<F36> for Values {
    fn get_feature(&self) -> Maybe<F36> {
        if self.0 & (1 << 4) != 0 {
            Maybe::Just(F36)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F37;
impl GetFeature<F37> for Values {
    fn get_feature(&self) -> Maybe<F37> {
        if self.0 & (1 << 5) != 0 {
            Maybe::Just(F37)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F38;
impl GetFeature<F38> for Values {
    fn get_feature(&self) -> Maybe<F38> {
        if self.0 & (1 << 6) != 0 {
            Maybe::Just(F38)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F39;
impl GetFeature<F39> for Values {
    fn get_feature(&self) -> Maybe<F39> {
        if self.0 & (1 << 7) != 0 {
            Maybe::Just(F39)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F40;
impl GetFeature<F40> for Values {
    fn get_feature(&self) -> Maybe<F40> {
        if self.0 & (1 << 8) != 0 {
            Maybe::Just(F40)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F41;
impl GetFeature<F41> for Values {
    fn get_feature(&self) -> Maybe<F41> {
        if self.0 & (1 << 9) != 0 {
            Maybe::Just(F41)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F42;
impl GetFeature<F42> for Values {
    fn get_feature(&self) -> Maybe<F42> {
        if self.0 & (1 << 10) != 0 {
            Maybe::Just(F42)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F43;
impl GetFeature<F43> for Values {
    fn get_feature(&self) -> Maybe<F43> {
        if self.0 & (1 << 11) != 0 {
            Maybe::Just(F43)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F44;
impl GetFeature<F44> for Values {
    fn get_feature(&self) -> Maybe<F44> {
        if self.0 & (1 << 12) != 0 {
            Maybe::Just(F44)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F45;
impl GetFeature<F45> for Values {
    fn get_feature(&self) -> Maybe<F45> {
        if self.0 & (1 << 13) != 0 {
            Maybe::Just(F45)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F46;
impl GetFeature<F46> for Values {
    fn get_feature(&self) -> Maybe<F46> {
        if self.0 & (1 << 14) != 0 {
            Maybe::Just(F46)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F47;
impl GetFeature<F47> for Values {
    fn get_feature(&self) -> Maybe<F47> {
        if self.0 & (1 << 15) != 0 {
            Maybe::Just(F47)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F48;
impl GetFeature<F48> for Values {
    fn get_feature(&self) -> Maybe<F48> {
        if self.0 & (1 << 16) != 0 {
            Maybe::Just(F48)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F49;
impl GetFeature<F49> for Values {
    fn get_feature(&self) -> Maybe<F49> {
        if self.0 & (1 << 17) != 0 {
            Maybe::Just(F49)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F50;
impl GetFeature<F50> for Values {
    fn get_feature(&self) -> Maybe<F50> {
        if self.0 & (1 << 18) != 0 {
            Maybe::Just(F50)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F51;
impl GetFeature<F51> for Values {
    fn get_feature(&self) -> Maybe<F51> {
        if self.0 & (1 << 19) != 0 {
            Maybe::Just(F51)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F52;
impl GetFeature<F52> for Values {
    fn get_feature(&self) -> Maybe<F52> {
        if self.0 & (1 << 20) != 0 {
            Maybe::Just(F52)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F53;
impl GetFeature<F53> for Values {
    fn get_feature(&self) -> Maybe<F53> {
        if self.0 & (1 << 21) != 0 {
            Maybe::Just(F53)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F54;
impl GetFeature<F54> for Values {
    fn get_feature(&self) -> Maybe<F54> {
        if self.0 & (1 << 22) != 0 {
            Maybe::Just(F54)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F55;
impl GetFeature<F55> for Values {
    fn get_feature(&self) -> Maybe<F55> {
        if self.0 & (1 << 23) != 0 {
            Maybe::Just(F55)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F56;
impl GetFeature<F56> for Values {
    fn get_feature(&self) -> Maybe<F56> {
        if self.0 & (1 << 24) != 0 {
            Maybe::Just(F56)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F57;
impl GetFeature<F57> for Values {
    fn get_feature(&self) -> Maybe<F57> {
        if self.0 & (1 << 25) != 0 {
            Maybe::Just(F57)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F58;
impl GetFeature<F58> for Values {
    fn get_feature(&self) -> Maybe<F58> {
        if self.0 & (1 << 26) != 0 {
            Maybe::Just(F58)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F59;
impl GetFeature<F59> for Values {
    fn get_feature(&self) -> Maybe<F59> {
        if self.0 & (1 << 27) != 0 {
            Maybe::Just(F59)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F60;
impl GetFeature<F60> for Values {
    fn get_feature(&self) -> Maybe<F60> {
        if self.0 & (1 << 28) != 0 {
            Maybe::Just(F60)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F61;
impl GetFeature<F61> for Values {
    fn get_feature(&self) -> Maybe<F61> {
        if self.0 & (1 << 29) != 0 {
            Maybe::Just(F61)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F62;
impl GetFeature<F62> for Values {
    fn get_feature(&self) -> Maybe<F62> {
        if self.0 & (1 << 30) != 0 {
            Maybe::Just(F62)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F63;
impl GetFeature<F63> for Values {
    fn get_feature(&self) -> Maybe<F63> {
        if self.0 & (1 << 31) != 0 {
            Maybe::Just(F63)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F64;
impl GetFeature<F64> for Values {
    fn get_feature(&self) -> Maybe<F64> {
        if self.0 & (1 << 0) != 0 {
            Maybe::Just(F64)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F65;
impl GetFeature<F65> for Values {
    fn get_feature(&self) -> Maybe<F65> {
        if self.0 & (1 << 1) != 0 {
            Maybe::Just(F65)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F66;
impl GetFeature<F66> for Values {
    fn get_feature(&self) -> Maybe<F66> {
        if self.0 & (1 << 2) != 0 {
            Maybe::Just(F66)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F67;
impl GetFeature<F67> for Values {
    fn get_feature(&self) -> Maybe<F67> {
        if self.0 & (1 << 3) != 0 {
            Maybe::Just(F67)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F68;
impl GetFeature<F68> for Values {
    fn get_feature(&self) -> Maybe<F68> {
        if self.0 & (1 << 4) != 0 {
            Maybe::Just(F68)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F69;
impl GetFeature<F69> for Values {
    fn get_feature(&self) -> Maybe<F69> {
        if self.0 & (1 << 5) != 0 {
            Maybe::Just(F69)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F70;
impl GetFeature<F70> for Values {
    fn get_feature(&self) -> Maybe<F70> {
        if self.0 & (1 << 6) != 0 {
            Maybe::Just(F70)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F71;
impl GetFeature<F71> for Values {
    fn get_feature(&self) -> Maybe<F71> {
        if self.0 & (1 << 7) != 0 {
            Maybe::Just(F71)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F72;
impl GetFeature<F72> for Values {
    fn get_feature(&self) -> Maybe<F72> {
        if self.0 & (1 << 8) != 0 {
            Maybe::Just(F72)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F73;
impl GetFeature<F73> for Values {
    fn get_feature(&self) -> Maybe<F73> {
        if self.0 & (1 << 9) != 0 {
            Maybe::Just(F73)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F74;
impl GetFeature<F74> for Values {
    fn get_feature(&self) -> Maybe<F74> {
        if self.0 & (1 << 10) != 0 {
            Maybe::Just(F74)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F75;
impl GetFeature<F75> for Values {
    fn get_feature(&self) -> Maybe<F75> {
        if self.0 & (1 << 11) != 0 {
            Maybe::Just(F75)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F76;
impl GetFeature<F76> for Values {
    fn get_feature(&self) -> Maybe<F76> {
        if self.0 & (1 << 12) != 0 {
            Maybe::Just(F76)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F77;
impl GetFeature<F77> for Values {
    fn get_feature(&self) -> Maybe<F77> {
        if self.0 & (1 << 13) != 0 {
            Maybe::Just(F77)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F78;
impl GetFeature<F78> for Values {
    fn get_feature(&self) -> Maybe<F78> {
        if self.0 & (1 << 14) != 0 {
            Maybe::Just(F78)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F79;
impl GetFeature<F79> for Values {
    fn get_feature(&self) -> Maybe<F79> {
        if self.0 & (1 << 15) != 0 {
            Maybe::Just(F79)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F80;
impl GetFeature<F80> for Values {
    fn get_feature(&self) -> Maybe<F80> {
        if self.0 & (1 << 16) != 0 {
            Maybe::Just(F80)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F81;
impl GetFeature<F81> for Values {
    fn get_feature(&self) -> Maybe<F81> {
        if self.0 & (1 << 17) != 0 {
            Maybe::Just(F81)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F82;
impl GetFeature<F82> for Values {
    fn get_feature(&self) -> Maybe<F82> {
        if self.0 & (1 << 18) != 0 {
            Maybe::Just(F82)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F83;
impl GetFeature<F83> for Values {
    fn get_feature(&self) -> Maybe<F83> {
        if self.0 & (1 << 19) != 0 {
            Maybe::Just(F83)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F84;
impl GetFeature<F84> for Values {
    fn get_feature(&self) -> Maybe<F84> {
        if self.0 & (1 << 20) != 0 {
            Maybe::Just(F84)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F85;
impl GetFeature<F85> for Values {
    fn get_feature(&self) -> Maybe<F85> {
        if self.0 & (1 << 21) != 0 {
            Maybe::Just(F85)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F86;
impl GetFeature<F86> for Values {
    fn get_feature(&self) -> Maybe<F86> {
        if self.0 & (1 << 22) != 0 {
            Maybe::Just(F86)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F87;
impl GetFeature<F87> for Values {
    fn get_feature(&self) -> Maybe<F87> {
        if self.0 & (1 << 23) != 0 {
            Maybe::Just(F87)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F88;
impl GetFeature<F88> for Values {
    fn get_feature(&self) -> Maybe<F88> {
        if self.0 & (1 << 24) != 0 {
            Maybe::Just(F88)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F89;
impl GetFeature<F89> for Values {
    fn get_feature(&self) -> Maybe<F89> {
        if self.0 & (1 << 25) != 0 {
            Maybe::Just(F89)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F90;
impl GetFeature<F90> for Values {
    fn get_feature(&self) -> Maybe<F90> {
        if self.0 & (1 << 26) != 0 {
            Maybe::Just(F90)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F91;
impl GetFeature<F91> for Values {
    fn get_feature(&self) -> Maybe<F91> {
        if self.0 & (1 << 27) != 0 {
            Maybe::Just(F91)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F92;
impl GetFeature<F92> for Values {
    fn get_feature(&self) -> Maybe<F92> {
        if self.0 & (1 << 28) != 0 {
            Maybe::Just(F92)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F93;
impl GetFeature<F93> for Values {
    fn get_feature(&self) -> Maybe<F93> {
        if self.0 & (1 << 29) != 0 {
            Maybe::Just(F93)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F94;
impl GetFeature<F94> for Values {
    fn get_feature(&self) -> Maybe<F94> {
        if self.0 & (1 << 30) != 0 {
            Maybe::Just(F94)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F95;
impl GetFeature<F95> for Values {
    fn get_feature(&self) -> Maybe<F95> {
        if self.0 & (1 << 31) != 0 {
            Maybe::Just(F95)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F96;
impl GetFeature<F96> for Values {
    fn get_feature(&self) -> Maybe<F96> {
        if self.0 & (1 << 0) != 0 {
            Maybe::Just(F96)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F97;
impl GetFeature<F97> for Values {
    fn get_feature(&self) -> Maybe<F97> {
        if self.0 & (1 << 1) != 0 {
            Maybe::Just(F97)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F98;
impl GetFeature<F98> for Values {
    fn get_feature(&self) -> Maybe<F98> {
        if self.0 & (1 << 2) != 0 {
            Maybe::Just(F98)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F99;
impl GetFeature<F99> for Values {
    fn get_feature(&self) -> Maybe<F99> {
        if self.0 & (1 << 3) != 0 {
            Maybe::Just(F99)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F100;
impl GetFeature<F100> for Values {
    fn get_feature(&self) -> Maybe<F100> {
        if self.0 & (1 << 4) != 0 {
            Maybe::Just(F100)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F101;
impl GetFeature<F101> for Values {
    fn get_feature(&self) -> Maybe<F101> {
        if self.0 & (1 << 5) != 0 {
            Maybe::Just(F101)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F102;
impl GetFeature<F102> for Values {
    fn get_feature(&self) -> Maybe<F102> {
        if self.0 & (1 << 6) != 0 {
            Maybe::Just(F102)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F103;
impl GetFeature<F103> for Values {
    fn get_feature(&self) -> Maybe<F103> {
        if self.0 & (1 << 7) != 0 {
            Maybe::Just(F103)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F104;
impl GetFeature<F104> for Values {
    fn get_feature(&self) -> Maybe<F104> {
        if self.0 & (1 << 8) != 0 {
            Maybe::Just(F104)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F105;
impl GetFeature<F105> for Values {
    fn get_feature(&self) -> Maybe<F105> {
        if self.0 & (1 << 9) != 0 {
            Maybe::Just(F105)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F106;
impl GetFeature<F106> for Values {
    fn get_feature(&self) -> Maybe<F106> {
        if self.0 & (1 << 10) != 0 {
            Maybe::Just(F106)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F107;
impl GetFeature<F107> for Values {
    fn get_feature(&self) -> Maybe<F107> {
        if self.0 & (1 << 11) != 0 {
            Maybe::Just(F107)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F108;
impl GetFeature<F108> for Values {
    fn get_feature(&self) -> Maybe<F108> {
        if self.0 & (1 << 12) != 0 {
            Maybe::Just(F108)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F109;
impl GetFeature<F109> for Values {
    fn get_feature(&self) -> Maybe<F109> {
        if self.0 & (1 << 13) != 0 {
            Maybe::Just(F109)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F110;
impl GetFeature<F110> for Values {
    fn get_feature(&self) -> Maybe<F110> {
        if self.0 & (1 << 14) != 0 {
            Maybe::Just(F110)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F111;
impl GetFeature<F111> for Values {
    fn get_feature(&self) -> Maybe<F111> {
        if self.0 & (1 << 15) != 0 {
            Maybe::Just(F111)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F112;
impl GetFeature<F112> for Values {
    fn get_feature(&self) -> Maybe<F112> {
        if self.0 & (1 << 16) != 0 {
            Maybe::Just(F112)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F113;
impl GetFeature<F113> for Values {
    fn get_feature(&self) -> Maybe<F113> {
        if self.0 & (1 << 17) != 0 {
            Maybe::Just(F113)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F114;
impl GetFeature<F114> for Values {
    fn get_feature(&self) -> Maybe<F114> {
        if self.0 & (1 << 18) != 0 {
            Maybe::Just(F114)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F115;
impl GetFeature<F115> for Values {
    fn get_feature(&self) -> Maybe<F115> {
        if self.0 & (1 << 19) != 0 {
            Maybe::Just(F115)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F116;
impl GetFeature<F116> for Values {
    fn get_feature(&self) -> Maybe<F116> {
        if self.0 & (1 << 20) != 0 {
            Maybe::Just(F116)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F117;
impl GetFeature<F117> for Values {
    fn get_feature(&self) -> Maybe<F117> {
        if self.0 & (1 << 21) != 0 {
            Maybe::Just(F117)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F118;
impl GetFeature<F118> for Values {
    fn get_feature(&self) -> Maybe<F118> {
        if self.0 & (1 << 22) != 0 {
            Maybe::Just(F118)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F119;
impl GetFeature<F119> for Values {
    fn get_feature(&self) -> Maybe<F119> {
        if self.0 & (1 << 23) != 0 {
            Maybe::Just(F119)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F120;
impl GetFeature<F120> for Values {
    fn get_feature(&self) -> Maybe<F120> {
        if self.0 & (1 << 24) != 0 {
            Maybe::Just(F120)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F121;
impl GetFeature<F121> for Values {
    fn get_feature(&self) -> Maybe<F121> {
        if self.0 & (1 << 25) != 0 {
            Maybe::Just(F121)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F122;
impl GetFeature<F122> for Values {
    fn get_feature(&self) -> Maybe<F122> {
        if self.0 & (1 << 26) != 0 {
            Maybe::Just(F122)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F123;
impl GetFeature<F123> for Values {
    fn get_feature(&self) -> Maybe<F123> {
        if self.0 & (1 << 27) != 0 {
            Maybe::Just(F123)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F124;
impl GetFeature<F124> for Values {
    fn get_feature(&self) -> Maybe<F124> {
        if self.0 & (1 << 28) != 0 {
            Maybe::Just(F124)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F125;
impl GetFeature<F125> for Values {
    fn get_feature(&self) -> Maybe<F125> {
        if self.0 & (1 << 29) != 0 {
            Maybe::Just(F125)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F126;
impl GetFeature<F126> for Values {
    fn get_feature(&self) -> Maybe<F126> {
        if self.0 & (1 << 30) != 0 {
            Maybe::Just(F126)
        } else {
            Maybe::Nothing
        }
    }
}
#[derive(Clone, Copy)]
struct F127;
impl GetFeature<F127> for Values {
    fn get_feature(&self) -> Maybe<F127> {
        if self.0 & (1 << 31) != 0 {
            Maybe::Just(F127)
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
