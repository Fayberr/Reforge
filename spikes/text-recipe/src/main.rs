#[cfg(not(windows))]
fn main() {
    eprintln!("text-recipe runs on Windows");
}
#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
#[cfg(windows)]
mod win;

#[cfg(windows)]
mod gdi;

#[cfg(windows)]
struct AllocationCounter;
#[cfg(windows)]
static ALLOCATIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(windows)]
// SAFETY: every allocation operation forwards its exact layout and pointer to System.
unsafe impl std::alloc::GlobalAlloc for AllocationCounter {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: forwards the allocator contract unchanged.
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: forwards the allocator contract unchanged.
        unsafe { std::alloc::System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: forwards the allocator contract unchanged.
        unsafe { std::alloc::System.realloc(p, layout, size) }
    }
}
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: AllocationCounter = AllocationCounter;
