use answer_derive::Answer;

#[derive(Answer)]
struct Question;

#[test]
fn generated_answer() {
    assert_eq!(Question::answer(), super::double(21));
}
