// A comparison whose right operand is inferred from the comparison itself
// is still a builtin operator in a const fn, as in time's `carry!` macro.
trait MultipleOf<T, Output> {
    const VALUE: Output;
}

#[derive(Clone, Copy)]
struct Second;

#[derive(Clone, Copy)]
struct Minute;

impl MultipleOf<Second, i16> for Minute {
    const VALUE: i16 = 60;
}

impl MultipleOf<Second, u8> for Minute {
    const VALUE: u8 = 60;
}

impl MultipleOf<Second, f64> for Minute {
    const VALUE: f64 = 60.0;
}

const fn value<T: MultipleOf<U, O> + Copy, U, O>(_: T) -> O {
    T::VALUE
}

impl Second {
    const fn per_t<O>(larger: impl MultipleOf<Self, O> + Copy) -> O {
        value(larger)
    }
}

const fn wrap(v: i16) -> i16 {
    let max = Second::per_t(Minute);
    if v < max { v } else { v - max }
}

const fn equal(v: i16) -> bool {
    let max = Second::per_t(Minute);
    v == max
}

const fn reached(v: u8) -> bool {
    let max = Second::per_t(Minute);
    v >= max
}

const fn fraction(v: f64) -> bool {
    let max = Second::per_t(Minute);
    v > max
}

const fn carry(v: i16) -> (i16, u8) {
    match (v, 0, Second::per_t(Minute)) {
        (value, min, max) => {
            if value >= min {
                if value < max {
                    (value, 0)
                } else if value < 2 * max - min {
                    (value - (max - min), 1)
                } else {
                    (value - 2 * (max - min), 2)
                }
            } else {
                (value + max, 3)
            }
        }
    }
}

#[cfg(explicit_call)]
const fn explicit(v: i16) -> bool {
    let max = Second::per_t(Minute);
    v.lt(&max)
}

const WRAPPED: i16 = wrap(70);
const CARRIED: (i16, u8) = carry(130);

fn main() {
    println!("{} {} {}", WRAPPED, wrap(5), equal(60));
    println!("{} {} {}", reached(60), reached(59), fraction(60.5));
    println!(
        "{:?} {:?} {:?} {:?}",
        CARRIED,
        carry(70),
        carry(5),
        carry(-1)
    );
    #[cfg(explicit_call)]
    println!("{}", explicit(1));
}
