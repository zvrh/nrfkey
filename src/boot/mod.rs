use crate::{board::*, flash::*};
use cortex_m_rt::entry;
use embassy_futures::block_on;
use embassy_time::{Duration, Instant, with_timeout};

include!("install.rs");
include!("transfer.rs");
include!("../copy_boot.rs");
include!("provision.rs");
include!("secret.rs");

fn acl(i: usize, start: usize, end: usize, perm: u32) {
    let a = 0x4001e800 + 16 * i;
    wr(a, start as u32);
    wr(a + 4, (end - start) as u32);
    wr(a + 8, perm);
    assert_eq!(rd(a), start as u32);
    assert_eq!(rd(a + 4), (end - start) as u32);
    assert_eq!(rd(a + 8) & 6, perm);
}

fn dfu(s: State, current: Image, expected: [u8; 48]) -> ! {
    acl(1, current.slot, current.slot + SIZE, 2);
    acl(2, STORAGE, FLASH_END, 6);
    crate::heap();
    let p = init();
    let mut dog = watchdog(p.WDT);
    let mut tx = Transfer::new(expected, current);
    let mut hid = usb(p.USBD);

    let end = Instant::now() + Duration::from_secs(180);
    let mut idle = Instant::now() + Duration::from_secs(45);
    let mut buf = [0; 64];

    while Instant::now() < end && Instant::now() < idle {
        dog.pet();
        if tx.next == 0 {
            blink(DFU_CYAN, 350);
        } else {
            led(DFU_CYAN);
        }
        match block_on(with_timeout(Duration::from_millis(80), hid.read(&mut buf))) {
            Err(_) => continue,
            Ok(Err(_)) => {
                embassy_time::block_for(Duration::from_millis(20));
                continue;
            }
            Ok(Ok(64)) => {}
            _ => break,
        }

        let mut r = [0; 64];
        if buf[0] == 2 {
            // Commit verifies the payload before publishing the header.
            led(0x080808);
        }
        let result = tx.push(&buf);
        r[0] = if result.is_some() { 0 } else { 1 };
        r[4..8].copy_from_slice(&(tx.next as u32).to_le_bytes());
        if !matches!(
            block_on(with_timeout(Duration::from_secs(2), hid.write(&r))),
            Ok(Ok(()))
        ) {
            break;
        }

        match result {
            Some(true) => {
                if tx.boot {
                    request_copy(other(current.slot), tx.total);
                    reboot(NORMAL)
                }
                if tx.prepare(s).is_some() {
                    pulse(GREEN, 200);
                    reboot(NORMAL)
                }
                break;
            }
            Some(false) => idle = Instant::now() + Duration::from_secs(45),
            None => break,
        }
    }

    pulse(RED, 350);
    reboot(NORMAL)
}

#[entry]
fn main() -> ! {
    if locked() && rev3(rd(0x10000100), rd(0x10000104)) {
        wr(0x40000550, 0)
    }

    // Accept requests only after a software reset and consume each request once.
    let code = if rd(REASON) == 4 { rd(GP) } else { NORMAL };
    wr(GP, NORMAL);
    acl(0, 0, REQUEST, 2);
    let (s, current, trial) = install(state(), code == CONFIRM);

    if !trial && matches!(code, LOCK | LOCK_BASIC) && !locked() && provision_lock(code) {
        if code == LOCK {
            wr(0x40000550, 0);
        }
        reboot(NORMAL)
    }

    if !trial && code == UPDATE {
        let mut id = [0; 48];
        take_mail(&mut id);
        acl(3, ROOT, STATE, 6);
        dfu(s, current, id)
    }

    acl(4, REQUEST, ROOT, 2);
    storage_key();
    acl(3, ROOT, STATE, 6);
    acl(1, STATE, STORAGE, 2);
    if trial {
        acl(2, STORAGE, FLASH_END, 2);
        // Arm before the branch so a candidate that never reaches main() also rolls back.
        let _dog = watchdog(unsafe { embassy_nrf::peripherals::WDT::steal() });
        wr(GP, TRIAL)
    }
    unsafe {
        (*cortex_m::peripheral::SCB::PTR)
            .vtor
            .write((current.slot + HEADER) as u32);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        // Clear boot stack, heap and residual key material before handing over control.
        // No stack accesses are allowed once the wipe starts.
        core::arch::asm!(
        "ldr r2, [r0]","ldr r3, [r0, #4]",
        "movs r4, #0","2:","str r4, [r1], #4","cmp r1, r5","blo 2b",
        "msr msp, r2","bx r3",in("r0") current.slot+HEADER,
        in("r1") 0x20000000usize,in("r5") MAIL,
        options(noreturn,nostack)
        )
    }
}
