use palette::Color;

fn first(input: &Option<Vec<Color>>) -> Color {
    let available = input.as_deref().unwrap_or(&Color::ALL);
    available.first().copied().unwrap_or(Color::Green)
}

fn main() {
    assert!(first(&None) == Color::Blue);
    assert!(first(&Some(Vec::new())) == Color::Green);
    assert!(first(&Some(vec![Color::Green, Color::Blue])) == Color::Green);
}
