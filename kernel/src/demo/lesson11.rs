use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::device::pit;
use crate::device::terminal::terminal;
use crate::thread::scheduler::scheduler;
use crate::thread::thread::Thread;
use usrlib::user_api::{usr_thread_get_id, usr_thread_yield};

pub static THREADS_RUNNING: AtomicUsize = AtomicUsize::new(0);
const NUM_THREADS: usize = 3;

static NEXT_THREAD_ROW: AtomicUsize = AtomicUsize::new(0);

pub fn paging_demo() {
    THREADS_RUNNING.store(NUM_THREADS, Ordering::SeqCst);
    NEXT_THREAD_ROW.store(0, Ordering::SeqCst);

    let scheduler = scheduler();

    for _ in 0..NUM_THREADS {
        let thread = Thread::new_user_thread(thread_entry, crate::process::process::kernel_process_id());
        scheduler.ready(thread);
    }
}

fn thread_entry() {
    let tid = usr_thread_get_id();
    let row = NEXT_THREAD_ROW.fetch_add(1, Ordering::SeqCst);
    let max_counter = 500 * (row + 1);
    let mut counter = 1usize;

    loop {
        if let Some(mut terminal) = terminal().try_lock() {
            terminal.set_pos(8, 8 + row * 2);
            print_terminal!(
                &mut terminal,
                "Thread [{}]: {} (counter at {:p})",
                tid,
                counter,
                ptr::from_ref(&counter)
            );
        }

        if counter % 10 == 0 {
            usr_thread_yield();
        }

        counter += 1;

        if counter > max_counter {
            let mut terminal = terminal().lock();
            terminal.set_pos(8, 8 + row * 2);
            print_terminal!(
                &mut terminal,
                "Thread [{}]: {} (counter at {:p}) <EXITED>",
                tid,
                max_counter,
                ptr::from_ref(&counter)
            );

            THREADS_RUNNING.fetch_sub(1, Ordering::SeqCst);
            return;
        }

        // be more cooperative
        let start = pit::system_time();
        while pit::system_time() - start < 15 {
            core::hint::spin_loop();
        }
    }
}
