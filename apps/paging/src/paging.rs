#![no_std]

use core::arch::asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;
use core::ptr;
use core::str;
use usrlib::user_api::{
    usr_get_system_time, usr_print, usr_process_get_id, usr_thread_exit, usr_thread_get_id,
    usr_thread_yield,
};

const RUN_MS: u64 = 1500;

struct LineBuffer {
    buf: [u8; 256],
    len: usize,
}

impl Write for LineBuffer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        if self.len + bytes.len() > self.buf.len() {
            return Err(fmt::Error);
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

#[unsafe(link_section = ".main")]
#[unsafe(no_mangle)]
fn main() {
    let pid = usr_process_get_id();
    let tid = usr_thread_get_id();
    let mut counter = 1usize;

    let start = usr_get_system_time();
    while usr_get_system_time() - start < RUN_MS {
        counter += 1;
        usr_thread_yield();
    }

    let rsp: usize;
    unsafe { asm!("mov {}, rsp", out(reg) rsp); }

    let mut line = LineBuffer { buf: [0; 256], len: 0 };
    let _ = writeln!(
        line,
        "User   | PID {:<3} TID {:<3} | RSP {:#018x} | &counter {:#018x}",
        pid, tid, rsp, ptr::from_ref(&counter) as usize
    );
    if let Ok(s) = str::from_utf8(&line.buf[..line.len]) {
        usr_print(s);
    }

    usr_thread_exit();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let _ = info;
    usr_thread_exit();
}
