use alloc::string::{String, ToString};
use crate::process::process;
use crate::shell::registry;
use crate::thread::scheduler::scheduler;

pub fn register() {
    registry::register("ps", "Show process snapshot information", run);
}

fn run(_args: &[String]) {
    let active_pid = scheduler().get_active_pid();
    let processes = process::get_processes();

    println!("Process information:");
    println!("  Active process: P{}", active_pid);
    println!("  Processes:      {}", format_processes(&processes));
}

fn format_processes(processes: &[(usize, String)]) -> String {
    if processes.is_empty() {
        return String::from("(none)");
    }

    let mut result = String::new();
    for (i, (pid, name)) in processes.iter().enumerate() {
        if i > 0 {
            result.push(' ');
        }
        result.push('P');
        result.push_str(&pid.to_string());
        result.push_str(" (");
        result.push_str(name);
        result.push(')');
    }
    result
}
