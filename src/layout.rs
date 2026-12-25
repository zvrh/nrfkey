pub const PAGE: usize = 4096;
pub const HEADER: usize = 512;

pub const BOOT: usize = 0x9000;
pub const REQUEST: usize = 0x1c000;
pub const ROOT: usize = 0x1d000;
pub const STATE: usize = 0x1e000;
pub const SLOT_A: usize = STATE + 2 * PAGE;
pub const SIZE: usize = 0x40000;
pub const SLOT_B: usize = SLOT_A + SIZE;
pub const STORAGE: usize = SLOT_B + SIZE;
pub const FLASH_END: usize = 0x100000;

// Independent sequential-storage maps for records and commit journals.
pub const COLD: usize = STORAGE;
pub const COLD_HEAD: usize = COLD + 76 * PAGE;
pub const HOT: usize = COLD_HEAD + 4 * PAGE;
pub const HOT_HEAD: usize = HOT + 4 * PAGE;
const _: () = assert!(HOT_HEAD + 12 * PAGE == FLASH_END);

// GPREGRET carries boot requests and the trial flag across resets.
pub const NORMAL: u32 = 0;
pub const LOCK: u32 = 0xb6;
pub const LOCK_BASIC: u32 = 0xb7;
pub const UPDATE: u32 = 0xd6;
pub const TRIAL: u32 = 0x73;
pub const CONFIRM: u32 = 0xac;

const _: () = assert!(HEADER == 512 && STORAGE == 0xa0000 && STATE == ROOT + PAGE);

pub fn rev3(part: u32, variant: u32) -> bool {
    part == 0x52840 && matches!(variant.to_be_bytes(), [b'A', b'A', b'F', b'0'..=b'9'])
}

pub fn lock_request(part: u32, variant: u32) -> Option<u32> {
    (part == 0x52840).then_some(if rev3(part, variant) {
        LOCK
    } else {
        LOCK_BASIC
    })
}

// Byte offsets in the common signed manifest.
pub const APP_VERSION: usize = 192;
pub const BOOT_VERSION: usize = 196;
pub const SELECTOR: usize = 296;

pub fn release_status(read: impl Fn(usize) -> u32, running: usize) -> [u32; 5] {
    let app = read(running + APP_VERSION);
    let boot = read(BOOT + BOOT_VERSION);
    let target = read(BOOT + 8);
    let pending = read(BOOT + APP_VERSION) > app;
    let version = if pending {
        read(running + 8)
    } else {
        read(running + 8).max(target)
    };
    [
        version,
        read(running + 12).max(read(BOOT + 12)),
        boot,
        app,
        if pending { target } else { 0 },
    ]
}
