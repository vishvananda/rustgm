#[cfg_attr(not(no_copy), derive(Copy))]
#[derive(Clone)]
enum Task {
    Empty,
    Cost(u8),
}
impl Task {
    const WORK: [Task; 2] = [Task::Cost(19), Task::Cost(23)];
    const ALL: [Task; 3] = [Task::Empty, Task::WORK[1], Task::WORK[0]];
}
const COUNT: usize = Task::ALL.len();
struct Table([u8; COUNT]);
fn main() {
    let mut table = Table([0; COUNT]);
    for (index, task) in Task::ALL.iter().enumerate() {
        if let Task::Cost(cost) = task {
            table.0[index] = *cost;
        }
    }
    println!("{}", table.0[1] + table.0[2]);
}
