struct Score(u32);

impl Score {
    fn sum(scores: impl IntoIterator<Item = Self>) -> Self {
        let mut total = 0;
        for score in scores {
            total += score.0;
        }
        Self(total)
    }
}

fn combine<I: IntoIterator<Item = Score>>(scores: I) -> Score {
    Score::sum(scores)
}

fn apply(callback: Box<dyn Fn(Vec<Score>) -> Score + Send>) -> u32 {
    callback(vec![Score(4), Score(8)]).0
}

fn main() {
    #[cfg(wrong_item)]
    {
        let _: Box<dyn Fn(Vec<u32>) -> Score + Send> = Box::new(Score::sum);
    }
    #[cfg(not(wrong_item))]
    {
        assert_eq!(apply(Box::new(Score::sum)), 12);
        let callback: Box<dyn Fn(Vec<Score>) -> Score + Send> = Box::new(combine);
        assert_eq!(apply(callback), 12);
    }
}
