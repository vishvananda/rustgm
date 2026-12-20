struct State(u16);
struct Advance {
    state: Option<Box<State>>,
    before: Vec<u16>,
}
struct Game(State);
impl Game {
    fn prepare(&self, advance: &mut Advance) -> u16 {
        let (state, before) = advance.state.as_deref().map_or_else(
            || (&self.0, advance.before.clone()),
            |state| (state, Vec::new()),
        );
        let value = state.0 + before.len() as u16;
        advance.state = Some(Box::new(State(value)));
        value + state.0
    }
}
fn main() {
    let game = Game(State(7));
    let mut advance = Advance {
        state: None,
        before: vec![3],
    };
    assert_eq!(game.prepare(&mut advance), 8);
    advance.state = Some(Box::new(State(11)));
    assert_eq!(game.prepare(&mut advance), 11);
}
