struct Unit<'a> {
    data: &'a u32,
}
struct Plan<'a> {
    owner: &'a u32,
    unit: Unit<'a>,
}
fn run<'a>(owner: &u32, unit: Unit<'a>) -> Plan<'a> {
    let plan = |unit| Plan { owner, unit };
    plan(unit)
}
fn main() {}
