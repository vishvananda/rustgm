struct Groups<I, const N: usize>(I);

impl<I: Iterator, const N: usize> Iterator for Groups<I, N>
where
    I::Item: Copy,
{
    type Item = [I::Item; N];
    fn next(&mut self) -> Option<Self::Item> {
        Some([self.0.next()?; N])
    }
}

fn agree<T: PartialEq>(items: &[T]) -> bool {
    #[cfg(wrong)]
    let mut groups = Groups::<_, 3>(items.iter());
    #[cfg(not(wrong))]
    let mut groups = Groups(items.iter());
    groups.all(|[left, right]| left == right)
}

fn main() {
    println!("{}", agree(&[2, 3]));
}
