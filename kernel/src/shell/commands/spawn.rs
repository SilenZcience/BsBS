use alloc::string::String;
use crate::shell::registry;
use crate::thread::scheduler::scheduler;

pub fn register() {
    registry::register("spawn", "Spawn an application (usage: spawn [/apps/hello])", run);
}

fn run(args: &[String]) {
    let path = args.first().map(String::as_str).unwrap_or("/apps/hello");

    match scheduler().spawn_process(path) {
        Some(tid) => {
            println!("Spawned '{}' as thread T{}.", path, tid);
            scheduler().yield_cpu();
        }
        None => {
            println!("Failed to spawn '{}': file not found or could not be loaded.", path);
        }
    }
}
