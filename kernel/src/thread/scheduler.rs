/*
 * A basic round-robin scheduler for cooperative threads.
 * Priorities are not supported.
 *
 * Author: Michael Schoettner, Heinrich Heine University Duesseldorf, 2023-05-15
 *         Fabian Ruhland, Heinrich Heine University Duesseldorf, 2026-01-15
 * License: GPLv3
 */

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt::Display;
use core::fmt;
use log::debug;
// use crate::allocator;
use crate::consts::{PAGE_SIZE, USER_CODE_VIRT_START};
use crate::filesystem::tarfs::filesystem;
use crate::library::queue::LinkedQueue;
use crate::paging::frames::{PhysAddr, FRAME_ALLOCATOR};
use crate::paging::pages;
use crate::process::process::{self, Process};
use crate::thread::idle_thread::idle_thread;
use crate::thread::thread::Thread;
use usrlib::once::Once;
use usrlib::spinlock::Spinlock;

/// Global scheduler instance
static SCHEDULER: Once<Scheduler> = Once::new();

/// Global access to the scheduler.
pub fn scheduler() -> &'static Scheduler {
    SCHEDULER.init(Scheduler::new)
}

/// Unlock the scheduler state.
/// This function is called from assembly code.
/// Usually, the mutex would be unlocked automatically when going out of scope.
/// However, since we switch to a different thread in `yield_cpu()` and `exit()`,
/// the scope is not left and the mutex remains locked.
/// As a workaround, we provide this function to unlock the scheduler manually.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unlock_scheduler() {
    unsafe {
        scheduler().state.force_unlock();
    }
}

/// The state of the scheduler.
/// It contains the active thread and the ready queue with all other threads.
/// The state is contained in its own struct so that it can be locked via a mutex.
struct SchedulerState {
    active_thread: Option<Box<Thread>>,
    ready_queue: LinkedQueue<Box<Thread>>,
    terminated_threads: LinkedQueue<Box<Thread>>,
    initialized: bool
}

/// Represents the scheduler.
/// It is round-robin-based and uses a queue to manage the threads.
pub struct Scheduler {
    state: Spinlock<SchedulerState>,
}

impl Scheduler {
    /// Create a new scheduler instance with an empty ready queue
    /// and an idle thread as the active thread.
    pub fn new() -> Self {
        let state = SchedulerState {
            active_thread: Some(Thread::new_kernel_thread(idle_thread)),
            ready_queue: LinkedQueue::new(),
            terminated_threads: LinkedQueue::new(),
            initialized: false
        };

        Scheduler { state: Spinlock::new(state) }
    }

    /// Get the ID of the currently active thread.
    pub fn get_active_tid(&self) -> usize {
        let state = self.state.lock();
        state.active_thread.as_ref().unwrap().id()
    }

    /// Get the process ID of the currently active process.
    pub fn get_active_pid(&self) -> usize {
        let state = self.state.lock();
        state.active_thread.as_ref().unwrap().process_id()
    }

    /// Create a new process that runs the given application. Returns its PID.
    pub fn spawn_process(&self, app_path: &str) -> Option<usize> {
        // Try to read the app image from the filesystem using `read_app_image`
        let (app_data_start, app_data_len) = Self::read_app_image(app_path)?;

        let process = Process::new(app_path);
        let pid = process.id();
        let address_space = unsafe { process.address_space() };

        unsafe { pages::map_user_app(address_space, app_data_start, app_data_len) };

        process::add_process(process);

        // Set the entry function to `USER_CODE_VIRT_START`
        let entry = unsafe { core::mem::transmute(USER_CODE_VIRT_START as *const u8) };

        // Create a new user thread that runs the application in the new process
        let thread = Thread::new_user_thread(entry, pid);

        self.ready(thread);
        Some(pid)
    }


    /// Read the application at the given path from the filesystem.
    /// The application is loaded into physical memory, and the address and size in bytes are returned.
    /// Memory is allocated using the physical page frame allocator and must be freed manually by the caller.
    pub fn read_app_image(path: &str) -> Option<(PhysAddr, usize)> {
        let fs = filesystem();
        let handle = fs.open(path).ok()?;
        let size = fs.size(handle).ok()?;

        if size == 0 {
            let _ = fs.close(handle);
            return None;
        }

        let num_frames = size.div_ceil(PAGE_SIZE);
        let start_addr = unsafe { FRAME_ALLOCATOR.lock().alloc_block(num_frames) };

        let Some(start_addr) = start_addr else {
            let _ = fs.close(handle);
            return None;
        };

        // Physical memory is identity mapped, so we can write directly to the allocated frames.
        let buffer = unsafe { core::slice::from_raw_parts_mut(start_addr.as_mut_ptr::<u8>(), size) };
        let read_result = fs.read(handle, buffer);
        let _ = fs.close(handle);

        if read_result.ok() != Some(size) {
            unsafe { FRAME_ALLOCATOR.lock().free_block(start_addr, num_frames) };
            return None;
        }

        Some((start_addr, size))
    }

    pub fn thread_stats(&self) -> (usize, usize, usize) {
        let state = self.state.lock();

        (
            state.active_thread.as_ref().unwrap().id(),
            state.ready_queue.len(),
            state.terminated_threads.len()
        )
    }

    /// Get the IDs of all threads in the system
    pub fn thread_ids(&self) -> (usize, Vec<usize>, Vec<usize>) {
        let state = self.state.lock();

        let mut ready_ids = Vec::new();
        state.ready_queue.for_each(|thread| ready_ids.push(thread.id()));

        let mut terminated_ids = Vec::new();
        state.terminated_threads.for_each(|thread| terminated_ids.push(thread.id()));

        (
            state.active_thread.as_ref().unwrap().id(),
            ready_ids,
            terminated_ids
        )
    }

    /// Start the scheduler.
    /// This function must only be called once.
    pub fn schedule(&self) {
        let mut state = self.state.lock();

        // The active thread is never None, since we must at least have the idle thread.
        state.initialized = true;
        state.active_thread.as_mut().unwrap().start();
    }

    /// Register a new thread in the ready queue.
    pub fn ready(&self, thread: Box<Thread>) {
        let mut state = self.state.lock();

        state.ready_queue.enqueue(thread);
    }

    /// Terminate the current (calling) thread and switch to the next one.
    pub fn exit(&self) {
        let mut state = self.state.lock();

        // The active thread is never None, since we must at least have the idle thread.
        let mut current = state.active_thread.take().unwrap();
        // The idle thread never exits, so there must be at least one thread in the queue.
        let next = state.ready_queue.dequeue().unwrap();

        let current_ptr: *mut Thread = &mut *current;

        // Set the dequeued thread as the active thread,
        // overwriting the current one, which we want to exit.
        state.active_thread = Some(next);

        state.terminated_threads.enqueue(current);

        unsafe {
            // Switch to the next thread.
            // `current_ptr` still points to the old thread we want to exit,
            // while `state.active_thread` contains the next one.
            Thread::switch(current_ptr, state.active_thread.as_mut().unwrap().as_mut());
        }
    }

    /// Yield the CPU and switch to the next thread in the ready queue.
    pub fn yield_cpu(&self) {
        let mut state = match self.state.try_lock() {
            Some(guard) => guard,
            None => return
        };

        if !state.initialized {
            return;
        }

        if crate::allocator::global::is_allocator_locked() {
            return;
        }

        let mut current = state.active_thread.take().unwrap();

        match state.ready_queue.dequeue() {
            Some(mut next) => {
                let current_ptr: *mut Thread = &mut *current;
                let next_ptr: *mut Thread = &mut *next;

                state.active_thread = Some(next);

                state.ready_queue.enqueue(current);

                unsafe {
                    Thread::switch(current_ptr, next_ptr);
                }
            }
            None => {
                state.active_thread = Some(current);
            }
        }
    }

    pub fn cleanup_terminated_threads(&self) {
        loop {
            // Release the scheduler lock before removing the process and dropping
            // the thread, so we do not acquire the process list lock while holding it.
            let thread = {
                let mut state = self.state.lock();
                state.terminated_threads.dequeue()
            };

            let Some(thread) = thread else {
                break;
            };

            let pid = thread.process_id();
            if pid != process::kernel_process_id() {
                process::remove_process(pid);
            }

            debug!("Freeing terminated thread ID={}", thread.id());
        }
    }

    /// Kill the thread with the given ID by removing it from the ready queue.
    /// Returns true if a thread was removed, false otherwise.
    pub fn kill(&self, to_kill_id: usize) -> bool {
        debug!("Killing thread with ID={}", to_kill_id);

        let mut state = self.state.lock();

        match state.ready_queue.remove(|thread| thread.id() == to_kill_id) {
            Some(mut thread) => {
                // invoke cleanup handler
                thread.run_kill_handler();
                true
            }
            None => false
        }
    }

    /// Kill the process with the given PID and all its threads. Returns false if the
    /// process does not exist or is the kernel process (which cannot be killed).
    pub fn kill_process(&self, pid: usize) -> bool {
        if pid == process::kernel_process_id() {
            return false;
        }

        let removed_threads: Vec<Box<Thread>> = {
            let mut state = self.state.lock();
            let mut threads = Vec::new();

            while let Some(thread) = state.ready_queue.remove(|thread| thread.process_id() == pid) {
                threads.push(thread);
            }

            threads
        };

        let found_threads = !removed_threads.is_empty();
        for mut thread in removed_threads {
            thread.run_kill_handler();
        }

        let removed_process = process::remove_process(pid).is_some();

        found_threads || removed_process
    }
}

impl Display for Scheduler {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let state = self.state.lock();
        let active = state.active_thread.as_ref().unwrap();

        write!(f, "active: {}, ready: {}, terminated: {}", active, state.ready_queue, state.terminated_threads)
    }
}
