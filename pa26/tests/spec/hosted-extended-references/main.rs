struct Card {
    back: Option<&'static Card>,
    side: Option<&'static Card>,
    title: &'static str,
}
static OTHER: Card = Card {
    back: None,
    side: None,
    title: "back",
};
fn names(card: &Card) -> Vec<String> {
    let mut faces = vec![card];
    faces.extend(card.back.into_iter().chain(card.side));
    if let Some(other) = card.back {
        faces.extend([other]);
    }
    #[cfg(escape)]
    {
        let fixed: &'static Card = faces[0];
        let _ = fixed;
    }
    faces.iter().map(|f| f.title.to_string()).collect()
}
fn main() {
    let card = Card {
        back: Some(&OTHER),
        side: None,
        title: "front",
    };
    println!("{:?}", names(&card));
}
