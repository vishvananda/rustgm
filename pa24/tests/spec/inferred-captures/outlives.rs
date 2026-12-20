struct Unit<'a> {
    data: &'a u32,
}
struct Plan<'a> {
    owner: &'a u32,
    unit: Unit<'a>,
}
fn run<'a, 'b: 'a>(owner: &'b u32, unit: Unit<'a>) -> Plan<'a> {
    let plan = |unit| Plan { owner, unit };
    plan(unit)
}
fn main() {
    let n = 4;
    let v = run(&6, Unit { data: &n });
    let _ = 1 / ((*v.owner + *v.unit.data == 10) as u8);
}
