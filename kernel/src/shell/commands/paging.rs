use alloc::string::String;
use crate::shell::registry;

pub fn register() {
    registry::register("paging", "Paging mechanism demo", run);
}

fn run(_args: &[String]) {
    crate::demo::lesson11::paging_demo();
}
