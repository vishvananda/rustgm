use std::process::Command;

fn main() {
    let mut command = Command::new("child");
    command.env_remove("PROBE");
    println!("{:?}", command.get_envs().next());

    command.env_clear().env_remove("PROBE");
    println!("{:?}", command.get_envs().next());
}
