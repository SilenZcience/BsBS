use alloc::vec::Vec;
use core::arch::asm;
use core::ptr;

use crate::consts::USER_CODE_VIRT_START;
use crate::device::pit;
use crate::device::terminal::{print, terminal};
use crate::paging::pages;
use crate::process::process::{self, Process};
use crate::thread::scheduler::{scheduler, Scheduler};
use crate::thread::thread::Thread;

const THREADS_PER_GROUP: usize = 2;
/// Duration each demo thread keeps yielding before exiting cleanly.
const RUN_MS: usize = 1500;

pub fn paging_demo() {
    let (pid_a, cr3_a) = create_app_process("paging-a");
    let (pid_b, cr3_b) = create_app_process("paging-b");

    let kernel_pid = process::kernel_process_id();
    let kernel_cr3 = unsafe { process::get_address_space(kernel_pid) }
        .expect("kernel process address space not found")
        .as_phys_addr()
        .raw();

    {
        let mut term = terminal().lock();
        term.clear();
        print(&mut term, format_args!(
            "Lesson 11 Paging Demo: Address Spaces (CR3) and Stacks (RSP)\n\
             Group 1: 2 kernel threads        | PID {} -> CR3 {:#x}\n\
             Group 2: 2 user threads (proc A) | PID {} -> CR3 {:#x}\n\
             Group 3: 2 user threads (proc B) | PID {} -> CR3 {:#x}\n\n",
            kernel_pid, kernel_cr3, pid_a, cr3_a, pid_b, cr3_b
        ));
    }

    // Entry point of /apps/paging, mapped at USER_CODE_VIRT_START in both user processes.
    let user_entry: fn() = unsafe { core::mem::transmute(USER_CODE_VIRT_START as *const u8) };
    let sched = scheduler();
    let mut demo_tids = Vec::new();

    for _ in 0..THREADS_PER_GROUP {
        let thread = Thread::new_kernel_thread(kernel_thread_entry);
        demo_tids.push(thread.id());
        sched.ready(thread);
    }
    for pid in [pid_a, pid_b] {
        for _ in 0..THREADS_PER_GROUP {
            let thread = Thread::new_user_thread(user_entry, pid);
            demo_tids.push(thread.id());
            sched.ready(thread);
        }
    }

    pit::wait(RUN_MS + 100); // magic buffer, fingers crossed

}

/// Load "/apps/paging" into a new process with its own address space. Returns (PID, CR3).
fn create_app_process(name: &str) -> (usize, u64) {
    let (app_start, app_len) = Scheduler::read_app_image("/apps/paging")
        .expect("Failed to load /apps/paging from initrd");

    let process = Process::new(name);
    let pid = process.id();
    let pml4 = unsafe { process.address_space() };
    let cr3 = pml4.as_phys_addr().raw();

    unsafe { pages::map_user_app(pml4, app_start, app_len) };
    process::add_process(process);

    (pid, cr3)
}

fn kernel_thread_entry() {
    let mut counter = 1usize;
    let start = pit::system_time();
    while pit::system_time() - start < RUN_MS {
        counter += 1;
        scheduler().yield_cpu();
    }

    let rsp: usize;
    unsafe { asm!("mov {}, rsp", out(reg) rsp); }

    crate::println!(
        "Kernel | PID {:<3} TID {:<3} | RSP {:#018x} | &counter {:#018x}",
        process::kernel_process_id(),
        scheduler().get_active_tid(),
        rsp,
        ptr::from_ref(&counter) as usize
    );
    // returning calls scheduler().exit() in kickoff_kernel_thread
}
