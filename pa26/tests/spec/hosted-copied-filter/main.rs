trait Nodes: Copy {
    type Id: Copy;
    type Incoming: Iterator<Item = Self::Id>;
    fn incoming(self, id: Self::Id) -> Self::Incoming;
}
#[derive(Copy, Clone)]
struct Net;
impl Nodes for Net {
    type Id = u8;
    type Incoming = std::option::IntoIter<u8>;
    fn incoming(self, id: u8) -> Self::Incoming {
        (id % 2 == 0).then_some(id).into_iter()
    }
}
struct Order<N> {
    queue: Vec<N>,
}
impl<N: Copy> Order<N> {
    fn start<G: Nodes<Id = N>, I: IntoIterator<Item = N>>(graph: G, input: I) -> Self {
        // incoming takes graph by value on every iteration.
        Order {
            queue: input
                .into_iter()
                .filter(|&n| graph.incoming(n).next().is_none())
                .collect(),
        }
    }
}
fn main() {
    let order = Order::start(Net, [1, 2, 3, 4]);
    assert_eq!(order.queue, [1, 3]);
}
