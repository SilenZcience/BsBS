/*
 * Contains a demo for testing system calls.
 */
#![no_std]

use core::panic::PanicInfo;
use core::str;
use usrlib::println;
use usrlib::user_api::{
    _fast_usr_get_key_event, _fast_usr_get_system_time, _fast_usr_hello_world,
    _fast_usr_thread_exit, _fast_usr_thread_get_id, _fast_usr_thread_wait, usr_thread_exit,
};

#[unsafe(link_section = ".main")]
#[unsafe(no_mangle)]
fn main() {
    println!("System Call Demo!\n");

    _fast_usr_hello_world();

    let system_time = _fast_usr_get_system_time();
    println!("System Time: {}", system_time);

    let thread_id = _fast_usr_thread_get_id();
    println!("Thread ID: {}\n", thread_id);

    println!("Type 'exit' to exit!");
    loop {
        let mut input = [0u8; 256];
        let mut input_len = 0usize;

        println!("Enter a line (press Enter to submit): ");

        loop {
            let key = _fast_usr_get_key_event();
            if let Some(key) = key && key.pressed() && key.ascii().is_some() {
                let key_char = key.ascii().unwrap();
                if key_char == '\r' {
                    break;
                } else if input_len < input.len() {
                    input[input_len] = key_char as u8;
                    input_len += 1;
                }
            }
        }

        let input_str = str::from_utf8(&input[..input_len]).unwrap_or("");
        if input_str == "exit" {
            println!("Exiting syscall demo...");
            _fast_usr_thread_wait(2000);
            println!("Exited syscall demo successfully!");
            break;
        }

        println!("You entered: {}", input_str);
    }

    _fast_usr_thread_exit();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{}", info);
    usr_thread_exit();
}
