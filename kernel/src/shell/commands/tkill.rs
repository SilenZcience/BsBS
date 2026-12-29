use alloc::string::String;
use crate::shell::registry;

pub fn register() {
    registry::register("tkill", "Kill a thread by ID (usage: tkill <tid>)", run);
}

fn run(args: &[String]) {
    let Some(arg) = args.first() else {
        println!("Usage: tkill <tid>");
        return;
    };

    let Ok(id) = arg.parse::<usize>() else {
        println!("Invalid thread ID: '{}'", arg);
        return;
    };

    if crate::thread::scheduler::scheduler().kill(id) {
        println!("Killed thread T{}", id);
    } else {
        println!("Thread T{} not found", id);
    }
}
