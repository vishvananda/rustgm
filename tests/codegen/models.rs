// This crate is compiled separately so the client has to use its metadata.
pub struct Cursor<'a> {
    pub bytes: &'a [u8],
    pub index: usize,
}

impl Cursor<'_> {
    #[inline]
    pub fn peek(&self) -> Result<Option<u8>, Box<usize>> {
        if self.index >= self.bytes.len() {
            return Ok(None);
        }
        Ok(Some(self.bytes[self.index]))
    }
}

#[derive(Clone, Copy, Hash)]
pub struct Id(pub u32);

impl Id {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, Hash)]
pub struct Stamp {
    pub when: u64,
    pub who: Id,
    pub value: Option<u32>,
}

#[derive(Clone, Copy, Hash)]
pub struct Entry {
    pub owner: Id,
    pub flags: u32,
    pub stamps: [Stamp; 48],
}

pub enum Change {
    Saved(Id, Box<Entry>),
    Added(Id),
    Removed(Vec<Id>),
}

pub struct History(pub Vec<Change>);

// A snapshot starts its own history. Cloning the entries is unnecessary.
impl Clone for History {
    fn clone(&self) -> Self {
        Self(Vec::new())
    }
}

#[derive(Clone)]
pub struct Position {
    pub entries: Vec<Entry>,
    pub queues: Vec<Vec<Id>>,
    pub history: History,
}

impl Position {
    pub fn get(&self, id: Id) -> &Entry {
        &self.entries[id.index()]
    }

    pub fn active(&self) -> &[Id] {
        self.queue(2)
    }

    pub fn queue(&self, group: usize) -> &[Id] {
        &self.queues[4 * group]
    }
}

pub struct Definition {
    pub id: u32,
    pub related: &'static [Id],
    pub weights: &'static [u64],
    pub actions: &'static [fn(u32) -> u32],
    pub labels: &'static [&'static str],
    pub successors: &'static [Id],
    pub overrides: &'static [Option<Id>],
}

impl Definition {
    pub const EMPTY: Self = Self {
        id: 0,
        related: &[],
        weights: &[],
        actions: &[],
        labels: &[],
        successors: &[],
        overrides: &[],
    };
}
