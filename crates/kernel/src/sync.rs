//! Interrupt-safe locks for short kernel critical sections.
use core::{
    arch::asm,
    cell::UnsafeCell,
    marker::PhantomData,
    ops::{Deref, DerefMut},
    sync::atomic::{AtomicBool, Ordering},
};

pub struct SpinLock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

// The atomic lock provides exclusive access to the cell.
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            held: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        let flags: usize;
        // Save IF before taking the lock so an interrupt on this CPU cannot
        // deadlock on a lock held by the interrupted code.
        #[cfg(target_arch = "x86_64")]
        unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
        #[cfg(target_arch = "x86")]
        unsafe { asm!("pushfd", "pop {}", "cli", out(reg) flags) };
        while self
            .held
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        Guard {
            lock: self,
            interrupts: flags & (1 << 9) != 0,
            cpu_local: PhantomData,
        }
    }
}

pub struct Guard<'a, T> {
    lock: &'a SpinLock<T>,
    interrupts: bool,
    // Interrupt state belongs to the CPU that acquired the guard.
    cpu_local: PhantomData<*mut ()>,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.held.store(false, Ordering::Release);
        if self.interrupts {
            unsafe { asm!("sti", options(nostack)) };
        }
    }
}
