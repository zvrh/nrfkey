extern crate alloc;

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

    pub fn erase(a: usize) {
        assert!(a % 4096 == 0 && a < 1048576);
        unsafe { (&raw mut FLASH).cast::<u8>().add(a).write_bytes(255, 4096) }
    }

    pub fn program(a: usize, d: &[u8]) {
        assert!(a % 4 == 0 && bytes(a, d.len()).iter().all(|x| *x == 255));
        unsafe {
            (&raw mut FLASH)
                .cast::<u8>()
                .add(a)
                .copy_from_nonoverlapping(d.as_ptr(), d.len())
        }
    }
}

use flash::*;

include!("../../../src/boot/install.rs");

use opensk::api::persist::Persist;

include!("../../../src/app/gesture.rs");
include!("../../../src/boot/transfer.rs");

fn packet(off: usize, data: &[u8]) -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = if data.is_empty() { 2 } else { 1 };
    b[1] = data.len() as u8;
    b[4..8].copy_from_slice(&(off as u32).to_le_bytes());
    b[8..8 + data.len()].copy_from_slice(data);
    b
}

fn upload(b: &[u8], id: [u8; 48]) -> Option<bool> {
    let mut t = Transfer::new(id, confirmed(state()));
    for part in [&b[..HEADER], &b[HEADER..]] {
        for data in part.chunks(56) {
            assert_eq!(t.push(&packet(t.next, data))?, false)
        }
    }
    t.push(&packet(b.len(), &[]))
}

fn main() {
    assert!(rev3(0x52840, 0x41414630));
    assert!(!rev3(0x52840, 0x41414430));
    assert!(!rev3(0x52832, 0x41414630));
    for t in [0, 1, 100, 449, 700, 1449] {
        assert_eq!(prompt_color(0x303000, t), 0x303000)
    }
    for t in [450, 699, 1150] {
        assert_eq!(prompt_color(0x303000, t), 0)
    }
    // Gesture inputs are logical press states after GPIO polarity conversion.
    for hold in [30, 5000, 8000] {
        let mut gesture = Gesture::default();
        assert!(!gesture.sample(0, false, hold));
        assert!(!gesture.sample(9000, false, hold));
        assert!(!gesture.sample(9010, true, hold));
        assert!(!gesture.sample(9010 + hold - 1, true, hold));
        assert!(gesture.sample(9010 + hold, true, hold));
        assert!(!gesture.sample(9010 + hold + 1, false, hold));
    }

    use UpdatePhase::*;
    let mut update = Gesture::default();
    assert_eq!(update.update_phase(0, true), Release);
    assert_eq!(update.update_phase(6000, true), Release);
    assert_eq!(update.update_phase(6010, false), Release);
    assert_eq!(update.update_phase(6039, false), Release);
    assert_eq!(update.update_phase(6040, false), Ready);
    assert_eq!(update.update_phase(6050, true), Holding);
    assert_eq!(update.update_phase(11049, true), Holding);
    assert_eq!(update.update_phase(11050, true), Approved);
    assert_ne!(update.update_phase(11051, true), Approved);

    let mut retry = Gesture::default();
    assert_eq!(retry.update_phase(0, false), Release);
    assert_eq!(retry.update_phase(30, false), Ready);
    assert_eq!(retry.update_phase(100, true), Holding);
    assert_eq!(retry.update_phase(5099, false), Release);
    assert_eq!(retry.update_phase(5129, false), Ready);
    assert_eq!(retry.update_phase(5130, true), Holding);
    assert_eq!(retry.update_phase(10129, true), Holding);
    assert_eq!(retry.update_phase(10130, true), Approved);
    println!("Update release guard, first hold, interruption and one-shot approval passed");

    let mut g = Gesture::default();
    assert!(!g.sample(0, true, 5000));
    assert!(!g.sample(8000, true, 5000));
    assert!(!g.sample(8100, false, 5000));
    assert!(!g.sample(8130, false, 5000));
    assert!(!g.sample(8140, true, 5000));
    assert!(!g.sample(13139, true, 5000));
    assert!(g.sample(13140, true, 5000));
    assert!(!g.sample(13141, true, 5000));
    println!("Rev3 lock gate and fresh long press passed");
    let factory = std::fs::read("target/test-data/test-factory.bin").unwrap();
    program(0, &factory);
    let (s, old, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(old.slot, SLOT_A);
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
    assert!(upload(&next, id).unwrap());
    // Complete but uncommitted download must not become executable.
    assert_eq!(install(state(), false).1, old);
    prepare(s).unwrap();
    let (_, candidate, trial) = install(state(), false);
    assert!(trial);
    assert_eq!(candidate.slot, SLOT_B);
    assert_eq!(candidate.id, id);
    // No confirmation: A remains untouched, including after an interrupted B write.
    let (s, restored, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(restored, old);
    prepare(s).unwrap();
    flash::flip(SLOT_B + HEADER + 100);
    let (s, restored, trial) = install(state(), false);
    assert_eq!(restored, old);
    assert!(!trial);
    assert!(upload(&next, id).unwrap());
    prepare(s).unwrap();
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
    assert!(upload(&same_a, a_id).unwrap());
    prepare(s).unwrap();
    assert!(install(state(), false).2);
    let (s, restored, trial) = install(state(), false);
    assert!(!trial);
    assert_eq!(restored, current);
    assert_eq!(s.old, id);

    // Reinstall the exact same signed bundle in each direction.
    for (payload, digest, slot) in [(&same_a, a_id, SLOT_A), (&next, id, SLOT_B)] {
        assert!(upload(payload, digest).unwrap());
        prepare(state()).unwrap();
        assert!(install(state(), false).2);
        let (confirmed, active, trial) = install(state(), true);
        assert!(!trial);
        assert_eq!(confirmed.old, digest);
        assert_eq!((active.slot, active.release, active.security), (slot, 8, 2));
    }
    println!("Same-version reinstall B -> A -> B and failed trial recovery passed");
    let s = state();
    let lower = std::fs::read("target/test-data/test-lower.img").unwrap();
    assert!(upload(&lower, hash(&lower[..HEADER])).unwrap());
    prepare(s).unwrap();
    assert!(install(state(), false).2);
    let (s, current, trial) = install(state(), true);
    assert!(!trial);
    assert_eq!(current.slot, SLOT_A);
    assert_eq!((current.release, current.security), (1, 2));
    let spare = if s.addr == STATE { STATE + PAGE } else { STATE };
    program(spare, &[11; 104]);
    assert_eq!(state().seq, s.seq);
    println!(
        "A -> B -> A, slot binding, HID order, trial rollback, corruption and version rules passed"
    );
    assert_eq!(
        (STORAGE, BANK_LEN, BANK_B, FLASH_END),
        (0xa0000, 192 * 1024, 0xd0000, 0x100000)
    );
    assert!(
        bytes(STORAGE, FLASH_END - STORAGE)
            .iter()
            .all(|b| *b == 255)
    );
    program(STORAGE + 4, &1u32.to_le_bytes());
    program(STORAGE, &KV_MAGIC.to_le_bytes());
    let mut s = store::Store::open(zeroize::Zeroizing::new([7; 32]), [1; 16]);
    // 191 x 1024 + 1016 + 8 bytes fill a bank exactly.
    for i in 0..191 {
        s.insert(1700 + i, &[i as u8; 972]).unwrap()
    }
    s.insert(1891, &[191; 964]).unwrap();
    assert_eq!(rd(BANK_B - 4), 0);
    assert!(s.insert(4, b"overflow").is_err());
    s.insert(1891, &[192; 964]).unwrap();
    assert_eq!(rd(FLASH_END - 4), 0);
    drop(s);
    let mut s = store::Store::open(zeroize::Zeroizing::new([7; 32]), [5; 16]);
    for i in 0..191 {
        assert_eq!(s.find(1700 + i).unwrap().unwrap(), vec![i as u8; 972])
    }
    assert_eq!(s.find(1891).unwrap().unwrap(), vec![192; 964]);
    for i in 1700..1892 {
        s.remove(i).unwrap()
    }
    println!("192 records, two 192 KiB banks: last word, overflow, compaction and restart passed");
    s.insert(1, &[]).unwrap();
    s.insert(2, b"secret").unwrap();
    for i in 0..400 {
        s.insert(3, &[i as u8; 500]).unwrap()
    }
    assert!(
        !bytes(STORAGE, 2 * BANK_LEN)
            .windows(6)
            .any(|v| v == b"secret")
    );

    s.remove(2).unwrap();
    drop(s);
    let s = store::Store::open(zeroize::Zeroizing::new([7; 32]), [2; 16]);
    assert_eq!(s.find(1).unwrap(), Some(vec![]));
    assert_eq!(s.find(2).unwrap(), None);
    assert_eq!(s.find(3).unwrap(), Some(vec![143; 500]));
    println!("Store compaction, empty values, deletion and restart passed");
    drop(s);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    assert!(
        std::panic::catch_unwind(|| store::Store::open(zeroize::Zeroizing::new([8; 32]), [3; 16]))
            .is_err()
    );
    let base = if rd(STORAGE + 4) > rd(BANK_B + 4) {
        STORAGE
    } else {
        BANK_B
    };
    flash::flip(base + 8 + 32);
    assert!(
        std::panic::catch_unwind(|| store::Store::open(zeroize::Zeroizing::new([7; 32]), [4; 16]))
            .is_err()
    );
    std::panic::set_hook(hook);
    println!("Encrypted storage: plaintext absence, wrong key and tag tamper rejection passed");
}
