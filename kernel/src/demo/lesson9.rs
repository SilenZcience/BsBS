/*
 * Contains a demo for testing system calls.
 *
 * Author: Fabian Ruhland, Heinrich Heine University Duesseldorf, 2026-05-28
 * License: GPLv3
 */

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, Ordering};

use usrlib::user_api::{
    _fast_usr_get_key_event, _fast_usr_get_system_time, _fast_usr_hello_world, _fast_usr_print,
    _fast_usr_thread_get_id, _fast_usr_thread_wait,
};
use crate::thread::scheduler::scheduler;
use crate::thread::thread::Thread;

pub static DEMO_RUNNING: AtomicBool = AtomicBool::new(false);

/// Start the syscall demo.
/// It reads keyboard input and prints to the terminal from a user thread.
pub fn syscall_demo() {
    DEMO_RUNNING.store(true, Ordering::SeqCst);

    let thread = Thread::new_user_thread(syscall_test_thread, crate::process::process::kernel_process_id());
    let scheduler = scheduler();

    scheduler.ready(thread);
    scheduler.yield_cpu();
}

/// Thread function for the syscall demo.
/// It reads a line from the keyboard, and once the user presses 'Enter',
/// the given line and the current system time are printed to the terminal.
fn syscall_test_thread() {
    _fast_usr_print("System Call Demo!\n\n");

    _fast_usr_hello_world();

    let system_time = _fast_usr_get_system_time();
    _fast_usr_print(&format!("System Time: {}\n", system_time));

    let thread_id = _fast_usr_thread_get_id();
    _fast_usr_print(&format!("Thread ID: {}\n\n", thread_id));

    _fast_usr_print("Type 'exit' to exit!\n");
    loop {
        let mut input = String::new();

        _fast_usr_print("Enter a line (press Enter to submit): \n");

        loop {
            let key = _fast_usr_get_key_event();
            if let Some(key) = key && key.pressed() && key.ascii().is_some() {
                let key_char = key.ascii().unwrap();
                // _fast_usr_print(&format!("[DBG] Key pressed: {}\n", key_char));
                if key_char == '\r' {
                    break;
                } else {
                    input.push(key_char);
                }
            }
        }

        if input == "exit" {
            _fast_usr_print("Exiting syscall demo...\n");
            _fast_usr_thread_wait(2000);
            _fast_usr_print("Exited syscall demo successfully!\n");
            break;
        }

        _fast_usr_print(&format!("You entered: {}\n", input));
    }

    DEMO_RUNNING.store(false, Ordering::SeqCst);
}
