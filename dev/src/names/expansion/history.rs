pub(super) enum History<T> {
    First(u32, T),
    Multiple(Vec<(u32, T)>),
}

impl<T: Copy> History<T> {
    pub(super) fn append(&mut self, at: u32, entry: T) {
        match self {
            Self::First(previous, value) => {
                *self = Self::Multiple(vec![(*previous, *value), (at, entry)]);
            }
            Self::Multiple(history) => history.push((at, entry)),
        }
    }

    pub(super) fn insert(&mut self, at: u32, entry: T) {
        match self {
            Self::First(time, value) if *time == at => *value = entry,
            Self::First(time, value) if *time > at => {
                *self = Self::Multiple(vec![(at, entry), (*time, *value)]);
            }
            Self::First(..) => self.append(at, entry),
            Self::Multiple(history) if history.last().is_some_and(|last| last.0 < at) => {
                history.push((at, entry));
            }
            Self::Multiple(history) => {
                match history.binary_search_by_key(&at, |&(revision, _)| revision) {
                    Ok(index) => history[index].1 = entry,
                    Err(index) => history.insert(index, (at, entry)),
                }
            }
        }
    }

    pub(super) fn at(&self, at: u32) -> Option<T> {
        self.find(at, |_| true)
    }

    pub(super) fn find(&self, at: u32, mut matches: impl FnMut(T) -> bool) -> Option<T> {
        match self {
            Self::First(first, entry) => (*first <= at && matches(*entry)).then_some(*entry),
            Self::Multiple(history) => {
                let end = history.partition_point(|version| version.0 <= at);
                history[..end]
                    .iter()
                    .rev()
                    .map(|&(_, entry)| entry)
                    .find(|&entry| matches(entry))
            }
        }
    }
}
