use crate::flash::*;
use embassy_nrf as _;
use sha2::{Digest, Sha384};
include!("copy_boot.rs");

#[cortex_m_rt::entry]
fn main() -> ! {
    resume_copy();
    let base = BOOT + HEADER;
    let n = rd(BOOT + 140) as usize;
    assert_eq!(bytes(BOOT, 8), b"NRFKZIP1");
    assert_eq!(rd(BOOT + 136) as usize, BOOT);
    assert!((8..=REQUEST - base).contains(&n) && n.is_multiple_of(4));
    assert_eq!(rd(BOOT + SELECTOR) as usize, BOOT);
    let sp = rd(base);
    let pc = rd(base + 4) as usize;
    assert!((0x20000008..=0x2003ff00).contains(&sp) && sp.is_multiple_of(8));
    assert!((base..base + n).contains(&pc) && pc % 2 == 1);
    assert!(Sha384::digest(bytes(base, n))[..] == *bytes(BOOT + 144, 48));
    unsafe {
        (*cortex_m::peripheral::SCB::PTR).vtor.write(base as u32);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        cortex_m::asm::bootload(base as *const u32)
    }
}
