struct Unit<'a> {
    data: &'a u32,
}
struct Plan<'a> {
    owner: &'a u32,
    unit: Unit<'a>,
}
fn run(owner: &u32, unit: Unit<'_>) -> u32 {
    let plan = |unit| Plan { owner, unit };
    let current = plan(unit);
    *current.owner + *current.unit.data
}
fn main() {
    let n = 4;
    let run = run(&6, Unit { data: &n });
    let _ = 1 / ((run == 10) as u8);
}
