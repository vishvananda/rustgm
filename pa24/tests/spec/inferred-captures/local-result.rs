struct Unit<'a> {
    data: &'a u32,
}
struct Plan<'a> {
    owner: &'a u32,
    unit: Unit<'a>,
}
fn run<'a>(owner: &'a u32) -> Plan<'a> {
    let plan = |unit| Plan { owner, unit };
    let local = 4;
    plan(Unit { data: &local })
}
fn main() {}
