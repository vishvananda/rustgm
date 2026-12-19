enum Tree<'a> {
    Left(Branch<'a>),
    Right(Branch<'a>),
    Leaf(u32),
}

struct Branch<'a> {
    next: &'a mut Tree<'a>,
}

enum Step<'a, 'b> {
    Next(&'b mut Tree<'a>),
    End,
}

impl<'a> Branch<'a> {
    fn get(&mut self, follow: bool) -> Step<'a, '_> {
        if follow { Step::Next(self.next) } else { Step::End }
    }
}

fn walk<'a, 'b>(mut node: &'b mut Tree<'a>, mut n: u32) -> Step<'a, 'b> {
    while n != 0 {
        node = match node {
            Tree::Left(left) => match left.get(n <= 2) {
                Step::Next(child) => {
                    let keep = &mut *child;
                    *child = Tree::Leaf(0);
                    keep
                }
                Step::End => return Step::End,
            },
            Tree::Right(right) => match right.get(n <= 3) {
                Step::Next(child) => child,
                Step::End => return Step::End,
            },
            _ => return Step::End,
        };
        n -= 1;
    }
    Step::Next(node)
}

fn main() {
    let mut leaf = Tree::Leaf(42);
    let mut branch = Tree::Right(Branch { next: &mut leaf });
    let mut root = Tree::Left(Branch { next: &mut branch });
    let answer = match walk(&mut root, 2) {
        Step::Next(Tree::Leaf(value)) => *value,
        _ => 0,
    };
    let _ = 1 / ((answer == 42) as u32);
}
