extern crate alloc;

#[path = "../../../src/board/touch/filter.rs"]
mod touch_filter;

#[path = "../../../src/release_key.rs"]
mod release_key;

#[path = "../../../src/app/store.rs"]
mod store;

#[allow(dead_code)]
mod flash {
    include!("../../../src/layout.rs");

    static mut FLASH: [u8; 1048576] = [255; 1048576];
    // Single-threaded. No references into an erased or programmed range survive writes.
    pub fn bytes(a: usize, n: usize) -> &'static [u8] {
        assert!(a + n <= 1048576);
        unsafe { std::slice::from_raw_parts((&raw const FLASH).cast::<u8>().add(a), n) }
    }

    pub fn rd(a: usize) -> u32 {
        u32::from_le_bytes(bytes(a, 4).try_into().unwrap())
    }

    pub fn flip(a: usize) {
        unsafe { FLASH[a] ^= 1 }
    }

    // Only the simulator thread owns the flash image and the injection budget.
    static mut BUDGET: Option<usize> = None;
    static mut ERASES: [u32; 256] = [0; 256];
    pub fn interrupt_after(words: Option<usize>) {
        unsafe {
            BUDGET = words;
        }
    }
    pub fn erases(from: usize, to: usize) -> u32 {
        (from / PAGE..to / PAGE).map(|i| unsafe { ERASES[i] }).sum()
    }
    pub fn restore(snapshot: &[u8]) {
        assert_eq!(snapshot.len(), FLASH_END - STORAGE);
        unsafe {
            FLASH[STORAGE..].copy_from_slice(snapshot);
        }
    }
    fn tick() {
        unsafe {
            if let Some(n) = BUDGET {
                if n == 0 {
                    std::panic::resume_unwind(Box::new("cut"));
                }
                BUDGET = Some(n - 1);
            }
        }
    }

    pub fn erase(a: usize) {
        tick();
        unsafe {
            ERASES[a / PAGE] += 1;
        }
        assert!(a.is_multiple_of(PAGE) && a < FLASH_END);
        unsafe { (&raw mut FLASH).cast::<u8>().add(a).write_bytes(255, 4096) }
    }

    pub fn program(a: usize, d: &[u8]) {
        assert!(a.is_multiple_of(4) && bytes(a, d.len()).iter().all(|x| *x == 255));
        for (i, part) in d.chunks(4).enumerate() {
            if part.iter().all(|b| *b == 255) {
                continue;
            }
            tick();
            let at = a + i * 4;
            unsafe {
                FLASH[at..at + part.len()].copy_from_slice(part);
            }
        }
    }
}

use flash::*;

include!("../../../src/boot/install.rs");
include!("../../../src/boot/provision.rs");

use opensk::api::persist::Persist;

include!("../../../src/app/gesture.rs");
include!("../../../src/boot/transfer.rs");
include!("../../../src/copy_boot.rs");

fn packet(off: usize, data: &[u8]) -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = if data.is_empty() { 2 } else { 1 };
    b[1] = data.len() as u8;
    b[4..8].copy_from_slice(&(off as u32).to_le_bytes());
    b[8..8 + data.len()].copy_from_slice(data);
    b
}

fn upload(b: &[u8], id: [u8; 48]) -> Option<bool> {
    committed_transfer(b, id).map(|_| true)
}

fn committed_transfer(b: &[u8], id: [u8; 48]) -> Option<Transfer> {
    let mut t = Transfer::new(id, confirmed(state()));
    for part in [&b[..HEADER], &b[HEADER..]] {
        for data in part.chunks(56) {
            assert!(!t.push(&packet(t.next, data))?)
        }
    }
    t.push(&packet(b.len(), &[]))?.then_some(t)
}

fn test_touch() {
    use touch_filter::{END, Filter, Reading, START};
    let scan = |delay| [START + delay; 9];
    for held in [180, 185, 200, 240] {
        let mut startup = Filter::default();
        let mut action = Gesture::default();
        for i in 0..700 {
            assert!(!action.sample(i * 15, startup.update(scan(held)), 30));
        }
        for (i, value) in [160, 159, 161, 160, 160].into_iter().enumerate() {
            let state = startup.update(scan(value));
            assert_eq!(state, (i == 4).then_some(false));
            assert!(!action.sample(10500 + i as u64 * 15, state, 30));
        }
        assert!(!action.sample(10575, startup.update(scan(160)), 30));
        assert!(!action.sample(10590, startup.update(scan(160)), 30));
        assert!(!action.sample(10605, startup.update(scan(held)), 30));
        assert!(!action.sample(10620, startup.update(scan(held)), 30));
        assert!(action.sample(10635, startup.update(scan(held)), 30));
    }

    let mut interrupted = Filter::default();
    assert_eq!(interrupted.update(scan(200)), Some(false));
    for _ in 0..4 {
        assert_eq!(interrupted.update(scan(160)), None);
    }
    assert!(interrupted.settling());
    assert_eq!(interrupted.update([0; 9]), None);
    assert!(!interrupted.settling());
    assert_eq!(interrupted.update(scan(160)), None);
    assert_eq!(interrupted.update(scan(200)), Some(false));
    for delay in [120, 160, 120, 160, 120, 160] {
        assert_eq!(interrupted.update(scan(delay)), None);
    }
    assert_eq!(interrupted.update(scan(200)), Some(false));
    println!("Touch at power-up, stable release, fresh contact and interrupted calibration passed");

    let mut filter = Filter::default();
    assert_eq!(filter.update([0; 9]), None);
    assert_eq!(filter.update([END; 9]), None);
    let mut sparse = [START - 1; 9];
    sparse[..4].fill(START + 160);
    assert_eq!(filter.update(sparse), None);
    sparse[4] = START + 160;
    assert_eq!(filter.update(sparse), Some(false));
    let mut noisy = scan(160);
    noisy[..4].fill(END - 1);
    assert_eq!(filter.update(noisy), Some(false));
    assert_eq!(filter.update(scan(179)), Some(false));
    assert_eq!(filter.update(scan(180)), Some(true));
    for _ in 0..700 {
        assert_eq!(filter.update(scan(200)), Some(true));
    }
    assert_eq!(filter.update(scan(170)), Some(true));
    assert_eq!(filter.update(scan(169)), Some(false));

    let mut low = Filter::default();
    assert_eq!(low.update(scan(40)), Some(false));
    assert_eq!(low.update(scan(51)), Some(false));
    assert_eq!(low.update(scan(52)), Some(true));

    let mut drift = Filter::default();
    assert_eq!(drift.update(scan(160)), Some(false));
    for _ in 0..256 {
        assert_eq!(drift.update(scan(175)), Some(false));
    }
    assert_eq!(drift.update(scan(185)), Some(false));

    let mut gesture = Gesture::default();
    assert!(!gesture.sample(0, filter.update(scan(160)), 30));
    assert!(!gesture.sample(30, filter.update(scan(160)), 30));
    let mut history = touch_filter::History::EMPTY;
    let seen = core::cell::Cell::new(0);
    history.push(0, Some(true));
    assert_eq!(history.read(0, &seen), Some(true));
    history.push(14, Some(false));
    history.push(28, Some(true));
    assert_eq!(history.read(28, &seen), None);
    history.push(42, None);
    history.push(56, Some(true));
    assert_eq!(history.read(56, &seen), None);
    history.push(86, Some(true));
    assert_eq!(history.read(86, &seen), None);
    history.push(100, Some(false));
    assert_eq!(history.read(100, &seen), Some(false));
    let last = Reading::new(40, filter.update(scan(200)).unwrap());
    assert!(!gesture.sample(40, last.at(40), 30));
    assert_eq!(last.at(69), Some(true));
    assert_eq!(last.at(70), None);
    assert!(!gesture.sample(70, last.at(70), 30));
    assert!(!gesture.sample(110, filter.update(scan(200)), 30));
    assert!(!gesture.sample(150, filter.update(scan(200)), 30));
    assert!(!gesture.sample(200, filter.update(scan(160)), 30));
    assert!(!gesture.sample(230, filter.update(scan(160)), 30));
    assert!(!gesture.sample(240, filter.update(scan(200)), 30));
    assert!(gesture.sample(270, filter.update(scan(200)), 30));

    for hold in [5000, 8000] {
        let mut gesture = Gesture::default();
        assert!(!gesture.sample(0, filter.update(scan(160)), hold));
        assert!(!gesture.sample(30, filter.update(scan(160)), hold));
        assert!(!gesture.sample(40, filter.update(scan(200)), hold));
        assert!(!gesture.sample(40 + hold, filter.update([0; 9]), hold));
        assert!(!gesture.sample(140 + hold, filter.update(scan(200)), hold));
        assert!(!gesture.sample(150 + 2 * hold, filter.update(scan(200)), hold));
    }
    println!("Touch capture window, median, drift, hysteresis and invalid scan recovery passed");
}

mod faults;
use faults::*;

fn main() {
    test_touch();
    assert!(rev3(0x52840, 0x41414630));
    assert!(!rev3(0x52840, 0x41414430));
    assert!(!rev3(0x52832, 0x41414630));
    assert_eq!(lock_request(0x52840, 0x41414630), Some(LOCK));
    assert_eq!(lock_request(0x52840, 0x41414430), Some(LOCK_BASIC));
    assert_eq!(lock_request(0x52832, 0x41414630), None);
    for t in [0, 1, 100, 449, 700, 1449] {
        assert_eq!(prompt_color(0x303000, t), 0x303000)
    }
    for t in [450, 699, 1150] {
        assert_eq!(prompt_color(0x303000, t), 0)
    }
    for hold in [30, 5000, 8000] {
        let mut g = Gesture::default();
        for t in [0, 15, 30] {
            assert!(!g.sample(t, Some(false), hold));
        }
        assert!(!g.sample(40, Some(true), hold));
        // Neither a stale hold nor a stale release can authorize.
        assert!(!g.sample(100 + hold, Some(true), hold));
        assert!(!g.sample(200 + hold, Some(false), hold));
        assert!(!g.sample(300 + hold, Some(false), hold));
        for t in (310 + hold..=310 + hold * 2).step_by(10) {
            assert!(!g.sample(t, Some(true), hold));
        }
        let start = 400 + hold * 2;
        for t in [start, start + 15, start + 30] {
            assert!(!g.sample(t, Some(false), hold));
        }
        for t in (0..hold).step_by(10) {
            assert!(!g.sample(start + 40 + t, Some(true), hold));
        }
        assert!(g.sample(start + 40 + hold, Some(true), hold));
        assert!(!g.sample(start + 41 + hold, Some(true), hold));
    }
    use UpdatePhase::*;
    let mut update = Gesture::default();
    assert!(Release.purple_on(0, Some(true)));
    assert!(!Release.purple_on(80, Some(true)));
    assert!(!Release.purple_on(0, Some(false)));
    assert!(!Release.purple_on(0, None));
    assert!(Ready.purple_on(80, Some(false)));
    assert!(!Ready.purple_on(300, Some(false)));
    assert!((0..5000).all(|ms| Holding.purple_on(ms, Some(true))));
    assert!(!Approved.purple_on(0, Some(true)));
    assert_eq!(update.update_phase(0, Some(true)), Release);
    assert_eq!(update.update_phase(6010, Some(false)), Release);
    assert_eq!(update.update_phase(6039, Some(false)), Release);
    assert_eq!(update.update_phase(6040, Some(false)), Ready);
    assert_eq!(update.update_phase(6050, Some(true)), Holding);
    assert_eq!(update.update_phase(11050, Some(true)), Release);
    assert_eq!(update.update_phase(11060, Some(false)), Release);
    assert_eq!(update.update_phase(11090, Some(false)), Ready);
    assert_eq!(update.update_phase(11100, Some(true)), Holding);
    assert_eq!(update.update_phase(11110, Some(false)), Release);
    assert_eq!(update.update_phase(11140, Some(false)), Ready);
    for t in (11150..16150).step_by(10) {
        assert_eq!(update.update_phase(t, Some(true)), Holding);
    }
    assert_eq!(update.update_phase(16149, Some(true)), Holding);
    assert_eq!(update.update_phase(16150, Some(true)), Approved);
    assert_eq!(update.update_phase(16151, Some(true)), Release);
    println!("SWD lock modes, fresh release, gaps, interruptions and one-shot approval passed");
    let factory = std::fs::read("target/test-data/test-factory.bin").unwrap();
    program(0, &factory);
    let (s, old, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(old.slot, SLOT_A);
    let boot = std::fs::read("target/test-data/update.boot").unwrap();
    let approved = hash(&boot[..HEADER]);
    let app_update = std::fs::read("target/test-data/test2.img").unwrap();
    assert!(upload(&app_update, hash(&app_update[..HEADER])).is_none());
    assert_eq!(release_status(rd, SLOT_A), [7, 1, 1, 1, 0]);
    assert!(upload(&boot, [0; 48]).is_none());
    for offset in [0, 8, 12, 16, 24, 28, 32, 80, 175, 176, 512] {
        let mut bad = boot.clone();
        bad[offset] ^= 1;
        assert!(upload(&bad, hash(&bad[..HEADER])).is_none());
    }
    assert!(
        committed_transfer(&boot, approved)
            .unwrap()
            .prepare(s)
            .is_none()
    );
    request_copy(SLOT_B, boot.len());
    flip(SLOT_B + 512);
    resume_copy();
    assert_eq!(rd(BOOT + 8), 7);
    flip(SLOT_B + 512);
    // Simulate a power cut after erasing the first destination page.
    interrupt_after(Some(1));
    assert!(std::panic::catch_unwind(resume_copy).is_err());
    interrupt_after(None);
    resume_copy();
    assert_eq!(bytes(BOOT, boot.len()), boot);
    assert_eq!(release_status(rd, SLOT_A), [7, 2, 2, 1, 8]);
    assert_eq!(rd(REQUEST + 56), u32::MAX);
    assert!(upload(&boot, approved).is_none());
    assert_eq!(confirmed(state()), old);
    erase(SLOT_B);
    println!("BOOT signature, staged copy, power recovery and replay checks passed");
    let next = std::fs::read("target/test-data/test2.img").unwrap();
    let id = hash(&next[..HEADER]);
    let same_a = std::fs::read("target/test-data/test-same.img").unwrap();
    assert!(upload(&same_a, hash(&same_a[..HEADER])).is_none());
    assert!(upload(&next, [0; 48]).is_none());
    assert_eq!(HEADER, 512);
    assert_eq!(SIZE, 256 * 1024);
    assert_eq!(id, hash(&next[..HEADER]));
    assert_ne!(id, hash(&same_a[..HEADER]));
    assert_eq!(&next[..SELECTOR], &same_a[..SELECTOR]);
    // Even damage to the other slot's signed digest invalidates the transfer.
    program(SLOT_B, &[0x55; 4]);
    for offset in [
        0, 8, 12, 16, 24, 28, 32, 79, 80, 84, 88, 135, 136, 231, 232, 236, 511,
    ] {
        let mut corrupt = next.clone();
        corrupt[offset] ^= 1;
        assert!(upload(&corrupt, hash(&corrupt[..HEADER])).is_none());
        assert_eq!(rd(SLOT_B), 0x55555555);
    }
    let mut corrupt = next.clone();
    corrupt[600] ^= 1;
    assert!(upload(&corrupt, id).is_none());
    assert!(image(SLOT_B).is_none());
    assert_eq!(install(state(), false).1, old);
    let mut t = Transfer::new(id, old);
    assert!(t.push(&packet(4, &[0; 4])).is_none());
    assert!(t.push(&packet(0, &[])).is_none());
    assert!(t.push(&packet(0, &[1; 3])).is_none());
    let mut oversize = packet(0, &[0; 56]);
    oversize[1] = 57;
    assert!(t.push(&oversize).is_none());
    // Ending exactly at a boundary must leave the following page untouched.
    let mut aligned = Transfer::new(id, old);
    for part in next[..PAGE].chunks(HEADER) {
        for b in part.chunks(56) {
            assert_eq!(aligned.push(&packet(aligned.next, b)), Some(false));
        }
    }
    let addr = SLOT_B + PAGE;
    let count = erases(addr, addr + PAGE);
    assert!(aligned.push(&packet(PAGE, &[])).is_none());
    assert_eq!(
        aligned.push(&packet(PAGE, &next[PAGE..PAGE + 4])),
        Some(false)
    );
    assert_eq!(erases(addr, addr + PAGE), count + 1);
    // A single report straddling the boundary must erase the next page once.
    let mut crossing = Transfer::new(id, old);
    for part in [&next[..HEADER], &next[HEADER..PAGE - 4]] {
        for b in part.chunks(56) {
            assert_eq!(crossing.push(&packet(crossing.next, b)), Some(false));
        }
    }
    assert_eq!(erases(addr, addr + PAGE), count + 1);
    assert_eq!(
        crossing.push(&packet(PAGE - 4, &next[PAGE - 4..PAGE + 4])),
        Some(false)
    );
    assert_eq!(erases(addr, addr + PAGE), count + 2);
    assert_eq!(bytes(addr - 4, 8), &next[PAGE - 4..PAGE + 4]);
    assert!(aligned.prepare(s).is_none());
    let tx = committed_transfer(&next, id).unwrap();
    flash::flip(SLOT_B + 32);
    assert!(tx.prepare(s).is_none());
    assert_eq!(state().phase, STABLE);
    let tx = committed_transfer(&next, id).unwrap();
    // Complete but uncommitted download must not become executable.
    assert_eq!(install(state(), false).1, old);
    tx.prepare(s).unwrap();
    let (_, candidate, trial) = install(state(), false);
    assert!(trial);
    assert_eq!(candidate.slot, SLOT_B);
    assert_eq!(candidate.id, id);
    // No confirmation: A remains untouched, including after an interrupted B write.
    let (s, restored, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(restored, old);
    committed_transfer(&next, id).unwrap().prepare(s).unwrap();
    flash::flip(SLOT_B + HEADER + 100);
    let (s, restored, trial) = install(state(), false);
    assert_eq!(restored, old);
    assert!(!trial);
    committed_transfer(&next, id).unwrap().prepare(s).unwrap();
    assert!(install(state(), false).2);
    // Even a confirmation must not promote an image damaged during trial.
    flash::flip(SLOT_B + HEADER + 100);
    let (s, restored, trial) = install(state(), true);
    assert_eq!(restored, old);
    assert!(!trial);
    committed_transfer(&next, id).unwrap().prepare(s).unwrap();
    assert!(install(state(), false).2);
    let (s, current, trial) = install(state(), true);
    assert!(!trial);
    assert_eq!(current.slot, SLOT_B);
    assert_eq!(s.old, id);
    assert_eq!(current.security, 2);
    assert_eq!(bytes(SLOT_A, factory.len() - SLOT_A), &factory[SLOT_A..]);
    assert!(upload(&factory[SLOT_A..], old.id).is_none());
    assert_eq!(bytes(SLOT_A, factory.len() - SLOT_A), &factory[SLOT_A..]);

    // The same release still has to pass a trial. Missing confirmation restores B.
    let a_id = hash(&same_a[..HEADER]);
    committed_transfer(&same_a, a_id)
        .unwrap()
        .prepare(s)
        .unwrap();
    assert!(install(state(), false).2);
    let (s, restored, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(restored, current);
    assert_eq!(s.old, id);

    // Reinstall the exact same signed bundle in each direction.
    for (payload, digest, slot) in [(&same_a, a_id, SLOT_A), (&next, id, SLOT_B)] {
        committed_transfer(payload, digest)
            .unwrap()
            .prepare(state())
            .unwrap();
        assert!(install(state(), false).2);
        let (confirmed, active, trial) = install(state(), true);
        assert!(!trial);
        assert_eq!(confirmed.old, digest);
        assert_eq!(
            (active.slot, rd(active.slot + 8), active.security),
            (slot, 8, 2)
        );
    }
    println!("Same-version reinstall B -> A -> B and failed trial recovery passed");
    let s = state();
    let lower = std::fs::read("target/test-data/test-lower.img").unwrap();
    assert!(upload(&lower, hash(&lower[..HEADER])).is_none());
    assert_eq!(release_status(rd, SLOT_B), [8, 2, 2, 2, 0]);
    let spare = if s.addr == STATE { STATE + PAGE } else { STATE };
    program(spare, &[11; 104]);
    assert_eq!(state().seq, s.seq);
    println!(
        "A -> B -> A, slot binding, HID order, trial rollback, corruption and version rules passed"
    );
    test_provisioning();
    test_storage_faults();
}
