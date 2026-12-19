pub trait Judge {
    fn judge(&self, n: u32) -> u32;
}

impl Judge for fn(u32) -> u32 {
    fn judge(&self, n: u32) -> u32 {
        self(n)
    }
}

pub struct Scale(pub u32);

impl Judge for Scale {
    fn judge(&self, n: u32) -> u32 {
        self.0 * n
    }
}

pub struct Part {
    pub judge: &'static dyn Judge,
    pub n: u32,
}

fn double(n: u32) -> u32 {
    n * 2
}

pub const DOUBLE: Part = Part { judge: &(double as fn(u32) -> u32), n: 3 };
pub const TRIPLE: Part = Part { judge: &Scale(3), n: 4 };
const PRIVATE: Part = Part { judge: &(double as fn(u32) -> u32), n: 5 };

pub fn private_part() -> u32 {
    PRIVATE.judge.judge(PRIVATE.n)
}

pub const fn part(judge: &'static dyn Judge, n: u32) -> Part {
    Part { judge, n }
}

pub const MADE: Part = part(&Scale(7), 6);
