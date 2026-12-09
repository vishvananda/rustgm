#![feature(const_convert, const_trait_impl, const_try)]
#![cfg_attr(staged_missing_compat, feature(staged_api))]
#![cfg_attr(
    staged_missing_compat,
    stable(feature = "probe_staged_api", since = "1.0.0")
)]
#![cfg_attr(staged_missing_compat, allow(internal_features))]

struct First(u32);
struct Second(u32);
struct Combined(u32);

const impl From<First> for Combined {
    fn from(error: First) -> Self {
        Self(100 + error.0)
    }
}
const impl From<Second> for Combined {
    fn from(error: Second) -> Self {
        Self(200 + error.0)
    }
}

const fn first(value: u32) -> Result<u32, First> {
    if value == 0 {
        Err(First(7))
    } else {
        Ok(value * 2)
    }
}

const fn second(value: u32) -> Result<u32, Second> {
    if value == 4 {
        Err(Second(11))
    } else {
        Ok(value + 1)
    }
}

const fn pipeline(value: u32) -> Result<u32, Combined> {
    let doubled = first(value)?;
    let incremented = second(doubled)?;
    Ok(incremented + 3)
}

const EARLY: Result<u32, Combined> = pipeline(0);
const LATE: Result<u32, Combined> = pipeline(2);
const DONE: Result<u32, Combined> = pipeline(3);

fn value(result: Result<u32, Combined>) -> u32 {
    match result {
        Ok(value) => value,
        Err(error) => error.0,
    }
}

fn main() {
    println!("{} {} {}", value(EARLY), value(LATE), value(DONE));
    let mut calls = 0;
    let total = [3, 5, 0, 7].into_iter().try_fold(0, |current, item| {
        calls += 1;
        Ok::<u32, Combined>(current + first(item)? + second(item)?)
    });
    println!("{} {}", value(total), calls);
}
