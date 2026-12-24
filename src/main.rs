#![no_std]
#![no_main]
#[cfg(feature = "boot")]
mod boot;
mod flash;
mod release_key;
extern crate alloc;

#[cfg(not(feature = "boot"))]
mod app;
mod board;

#[global_allocator]
static HEAP: embedded_alloc::LlffHeap = embedded_alloc::LlffHeap::empty();

fn heap() {
    const N: usize = if cfg!(feature = "boot") {
        16384
    } else {
        128 * 1024
    };
    static mut MEM: [u8; N] = [0; N];
    unsafe { HEAP.init((&raw mut MEM) as usize, N) }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        cortex_m::asm::wfi()
    }
}
