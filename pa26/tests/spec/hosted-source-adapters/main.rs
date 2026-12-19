use std::ops::ControlFlow;

fn stop_before<I>(iter: &mut I, limit: i16) -> ControlFlow<(i16, i16), i16>
where
    I: Iterator<Item = i16>,
{
    iter.try_fold(0, |sum, value| {
        if sum + value > limit {
            ControlFlow::Break((sum, value))
        } else {
            ControlFlow::Continue(sum + value)
        }
    })
}

fn chosen<'a>(items: &'a [u8], keep: impl Fn(u8) -> bool + 'a) -> impl Iterator<Item = u8> + 'a {
    items.iter().copied().filter(move |&x| keep(x))
}

mod mapped {
    trait Stream {}
    impl Stream for u8 {}
    impl Stream for u32 {}

    trait Parser<I, O, E> {
        fn map(self, input: I) -> Result<O, E>;
    }

    impl<F, I: Stream, O, E> Parser<I, O, E> for F
    where
        F: FnMut(&mut I) -> Result<O, E>,
    {
        fn map(mut self, mut input: I) -> Result<O, E> {
            self(&mut input)
        }
    }

    pub fn transform<T, U, F: Fn(T) -> U>(values: Vec<T>, f: F) -> Vec<U> {
        values.into_iter().map(|item| f(item)).collect()
    }
}

fn main() {
    assert_eq!(mapped::transform(vec![20u8, 34], |n| n + 8), [28, 42]);

    let mut values = (-8i16..=9).step_by(3).rev().map(i16::abs);
    let first = stop_before(&mut values, 13);
    let next = values.next();
    let second = stop_before(&mut values, 20);
    assert_eq!(first, ControlFlow::Break((12, 2)));
    assert_eq!(next, Some(5));
    assert_eq!(second, ControlFlow::Continue(8));

    let inputs = [1u8, 2, 3];
    let mut selected = inputs
        .iter()
        .filter(|&&n| n % 2 == 1)
        .flat_map(|&n| [n, n + 10])
        .peekable();
    assert_eq!(selected.peek(), Some(&1));
    assert_eq!(selected.collect::<Vec<_>>(), [1, 11, 3, 13]);

    let wanted = [1u8, 3];
    let mut kept = Vec::with_capacity(wanted.len());
    kept.extend(chosen(&inputs, |x| wanted.iter().any(|&y| y == x)));
    kept.push(5u8);
    assert_eq!(kept, [1, 3, 5]);

    let lines = ["ab", "", "c", "de"];
    let mapped: String = lines
        .iter()
        .copied()
        .flat_map(str::chars)
        .scan(0, |index, ch| {
            *index += 1;
            Some((ch, *index))
        })
        .filter_map(|(ch, n)| (n % 2 == 1).then_some(ch))
        .collect();
    println!("{mapped}");
}
