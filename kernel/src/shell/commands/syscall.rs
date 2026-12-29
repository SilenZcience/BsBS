use alloc::string::String;
use crate::process::process;
use crate::shell::registry;
use crate::thread::scheduler::scheduler;

pub fn register() {
    registry::register("syscall", "Syscall demo", run);
}

fn run(_args: &[String]) {
    let Some(pid) = scheduler().spawn_process("/apps/syscall") else {
        println!("Failed to spawn '/apps/syscall': file not found or could not be loaded.");
        return;
    };

    // Wait until the process exits so the shell does not compete with the demo for keys.
    while process::get_app_name(pid).is_some() {
        scheduler().yield_cpu();
    }
}
