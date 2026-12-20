fn read<'a, 'b>(left: &[&'a mut &'a u16], right: &[&'b mut &'b u16], yes: bool) -> u16 {
    let chosen = if yes { left } else { right };
    **chosen[0]
}
fn main() {}
