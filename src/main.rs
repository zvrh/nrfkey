#![no_std]
#![no_main]
#![cfg_attr(feature = "stage0", allow(dead_code))]
#[cfg(all(feature = "boot", not(feature = "stage0")))]
mod boot;
mod flash;
#[cfg(not(feature = "stage0"))]
mod release_key;
#[cfg(feature = "stage0")]
mod stage0;
#[cfg(not(feature = "stage0"))]
extern crate alloc;

#[cfg(feature = "app")]
mod app;
#[cfg(not(feature = "stage0"))]
mod board;

#[cfg(not(feature = "stage0"))]
#[global_allocator]
static HEAP: embedded_alloc::LlffHeap = embedded_alloc::LlffHeap::empty();

#[cfg(not(feature = "stage0"))]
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
