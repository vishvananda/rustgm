use std::cell::Cell;

struct Entry<'a> {
    value: i32,
    drops: &'a Cell<i32>,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + self.value);
    }
}

fn main() {
    let seen = Cell::new(0);
    let drops = Cell::new(0);
    let result: Result<Vec<_>, _> = [Some(2), None, Some(3), Some(5), Some(7)]
        .into_iter()
        .flatten()
        .map(|value| {
            seen.set(seen.get() * 10 + value);
            if value == 5 {
                Err(value)
            } else {
                Ok(Entry {
                    value,
                    drops: &drops,
                })
            }
        })
        .collect();
    match result {
        Err(code) => println!("{code} {} {}", seen.get(), drops.get()),
        Ok(_) => panic!("residual collection should terminate"),
    }

    let numbers: Option<Vec<u8>> = (2u8..=5)
        .filter_map(|n| if n % 2 == 0 { Some(Some(n * 3)) } else { None })
        .collect();
    if let Some(numbers) = numbers {
        println!("{} {} {}", numbers.len(), numbers[0], numbers[1]);
    } else {
        panic!("every retained value is present");
    }
}
