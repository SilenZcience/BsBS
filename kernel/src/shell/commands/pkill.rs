use alloc::string::String;
use crate::process::process;
use crate::shell::registry;
use crate::thread::scheduler::scheduler;

pub fn register() {
    registry::register("pkill", "Kill a process by ID (usage: pkill <pid>)", run);
}

fn run(args: &[String]) {
    let Some(arg) = args.first() else {
        println!("Usage: pkill <pid>");
        return;
    };

    let Ok(pid) = arg.parse::<usize>() else {
        println!("Invalid process ID: '{}'", arg);
        return;
    };

    if pid == process::kernel_process_id() {
        println!("Cannot kill kernel process P{}", pid);
        return;
    }

    if scheduler().kill_process(pid) {
        println!("Killed process P{}", pid);
    } else {
        println!("Process P{} not found", pid);
    }
}
