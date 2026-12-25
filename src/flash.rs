include!("layout.rs");

pub fn rd(a: usize) -> u32 {
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

pub fn wr(a: usize, v: u32) {
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

// The application may write only credential storage. The bootloader also manages root, state and image pages.
const WRITE_START: usize = if cfg!(feature = "stage0") {
    BOOT
} else if cfg!(feature = "boot") {
    REQUEST
} else {
    STORAGE
};
const NV: usize = 0x4001e000;

fn ready() {
    while rd(NV + 0x400) == 0 {}
}

fn mode(v: u32) {
    ready();
    wr(NV + 0x504, v);
    ready()
}

pub fn erase(a: usize) {
    assert!((WRITE_START..FLASH_END).contains(&a) && a.is_multiple_of(PAGE));
    mode(2);
    wr(NV + 0x508, a as _);
    mode(0);
    assert!((a..a + PAGE).step_by(4).all(|i| rd(i) == u32::MAX))
}

pub fn program(a: usize, data: &[u8]) {
    assert!(
        (WRITE_START..=FLASH_END).contains(&a)
            && a.is_multiple_of(4)
            && data.len() <= FLASH_END - a
    );
    // DFU and the storage adapter both provide complete NVMC words.
    let (words, tail) = data.as_chunks::<4>();
    assert!(tail.is_empty());
    mode(1);
    for (i, &w) in words.iter().enumerate() {
        let n = u32::from_le_bytes(w);
        if n != u32::MAX {
            wr(a + 4 * i, n);
            ready()
        }
        assert_eq!(rd(a + 4 * i), n);
    }
    mode(0)
}

pub fn bytes(a: usize, n: usize) -> &'static [u8] {
    assert!((BOOT..=FLASH_END).contains(&a) && n <= FLASH_END - a);
    unsafe { core::slice::from_raw_parts(a as *const u8, n) }
}

#[cfg(all(feature = "boot", not(feature = "stage0")))]
pub fn provision_lock(code: u32) -> bool {
    // Only the explicit touch-authorized lock path requests SWD protection.
    if lock_request(rd(0x10000100), rd(0x10000104)) != Some(code) {
        return false;
    }
    mode(1);
    wr(crate::board::UICR, 0);
    mode(0);
    rd(crate::board::UICR) == 0
}
