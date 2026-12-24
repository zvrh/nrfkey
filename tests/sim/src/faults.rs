use super::*;

pub(super) fn test_provisioning() {
    let fill = |buf: &mut [u8]| {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = i as u8;
        }
    };
    initialize_storage(fill).unwrap();
    let root = bytes(ROOT, 116).to_vec();
    // Replay each prefix in actual program order, including torn words.
    for cut in 0..=116 {
        erase(ROOT);
        erase(STORAGE);
        program(ROOT, &root[..cut]);
        initialize_storage(|b| {
            assert!(cut < 112);
            fill(b);
        })
        .unwrap();
        assert_eq!(bytes(ROOT, 112), &root[..112]);
        assert!(
            bytes(STORAGE, FLASH_END - STORAGE)
                .iter()
                .all(|b| *b == 255)
        );
        initialize_storage(|_| panic!("replaced root")).unwrap();
    }
    flip(ROOT);
    assert!(initialize_storage(fill).is_err());
    flip(ROOT);
    program(STORAGE + 8, &[0; 4]);
    flip(ROOT + 112);
    assert!(initialize_storage(fill).is_err());
    assert_eq!(rd(STORAGE + 8), 0);
    flip(ROOT + 112);
    erase(STORAGE);
    println!("Provisioning: all 117 write prefixes recover; damaged in-use roots rejected");
}

use opensk::api::persist::keys;
use opensk::ctap::status_code::{Ctap2StatusCode, CtapResult};

fn open(n: u32, trial: bool) -> CtapResult<store::Store> {
    let mut prefix = [0; 16];
    prefix[..4].copy_from_slice(&n.to_le_bytes());
    store::Store::open(zeroize::Zeroizing::new([7; 32]), prefix, trial)
}

fn cuts(k: usize, old: &[u8], new: Option<&[u8]>) {
    let snapshot = bytes(STORAGE, FLASH_END - STORAGE).to_vec();
    for cut in 0..2000 {
        restore(&snapshot);
        let mut s = open(100 + cut, false).unwrap();
        interrupt_after(Some(cut as usize));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(v) = new {
                s.insert(k, v)
            } else {
                s.remove(k)
            }
        }));
        interrupt_after(None);
        drop(s);
        let restarted =
            open(5000 + cut, false).unwrap_or_else(|e| panic!("restart at {cut}: {e:?}"));
        let value = restarted.find(k).unwrap();
        assert!(value.as_deref() == Some(old) || value.as_deref() == new);
        match outcome {
            Ok(result) => {
                result.unwrap();
                assert_eq!(value.as_deref(), new);
                println!("Key {k}: recovered {cut} simulated write interruptions");
                return;
            }
            Err(e) => assert_eq!(e.downcast_ref::<&str>(), Some(&"cut")),
        }
    }
    panic!("transaction did not finish");
}

pub(super) fn test_storage_faults() {
    assert_eq!(
        (COLD, COLD_HEAD, HOT, HOT_HEAD),
        (0xa0000, 0xec000, 0xf0000, 0xf4000)
    );
    let blank = bytes(STORAGE, FLASH_END - STORAGE).to_vec();
    let counter = keys::GLOBAL_SIGNATURE_COUNTER;
    let pin = keys::PIN_FAILS;
    let k = keys::CREDENTIALS.start;
    let mut s = open(1, false).unwrap();
    s.insert(k, b"private material").unwrap();
    s.insert(k + 1, &[]).unwrap();
    assert!(bytes(HOT, FLASH_END - HOT).iter().all(|b| *b == 255));
    let cold = bytes(COLD, HOT - COLD).to_vec();
    s.insert(pin, &[1]).unwrap();
    s.insert(counter, &0u32.to_le_bytes()).unwrap();
    assert_eq!(bytes(COLD, HOT - COLD), cold);
    assert!(!cold.windows(16).any(|b| b"private material" == b));
    drop(s);
    assert!(store::Store::open(zeroize::Zeroizing::new([8; 32]), [3; 16], false).is_err());
    let snapshot = bytes(STORAGE, FLASH_END - STORAGE).to_vec();
    let mut trial = open(2, true).unwrap();
    assert_eq!(trial.find(k + 1).unwrap(), Some(vec![]));
    assert!(trial.insert(k, b"bad").is_err() && trial.remove(pin).is_err());
    assert_eq!(bytes(STORAGE, FLASH_END - STORAGE), snapshot);
    drop(trial);
    cuts(pin, &[1], Some(&[2]));
    cuts(k, b"private material", None);
    let s = open(3, false).unwrap();
    assert_eq!(s.find(k).unwrap(), None);
    assert!(!s.iter().unwrap().any(|v| v.unwrap() == k));
    assert_eq!(s.find(pin).unwrap().unwrap(), [2]);
    drop(s);
    // Skip possible word padding and flip a byte in the deletion tag.
    let changed = (COLD..COLD_HEAD)
        .rev()
        .find(|&a| bytes(a, 1)[0] != cold[a - COLD])
        .unwrap();
    flip(changed - 4);
    assert!(open(4, false).is_err());
    flip(changed - 4);
    // Replay actual page recycling boundaries for both maps.
    for (start, end) in [(HOT, HOT_HEAD), (HOT_HEAD, FLASH_END)] {
        restore(&blank);
        let mut s = open(20, false).unwrap();
        let mut saved = blank.clone();
        let mut boundary = None;
        for n in 0u32..1000 {
            saved.copy_from_slice(bytes(STORAGE, FLASH_END - STORAGE));
            let old = erases(start, end);
            s.insert(counter, &n.to_le_bytes()).unwrap();
            if erases(start, end) > old {
                boundary = Some(n);
                break;
            }
        }
        drop(s);
        restore(&saved);
        let n = boundary.unwrap();
        cuts(counter, &(n - 1).to_le_bytes(), Some(&n.to_le_bytes()));
    }
    restore(&blank);
    let mut s = open(5, false).unwrap();
    assert!(s.insert(k, &[0; 4001]).is_err());
    s.insert(k, &[1; 4000]).unwrap();
    assert_eq!(s.find(k).unwrap().unwrap(), [1; 4000]);
    s.remove(k).unwrap();
    drop(s);
    restore(&blank);
    let mut s = open(6, false).unwrap();
    for i in 0..192 {
        s.insert(k + i, &[i as u8; 972]).unwrap();
    }
    for i in 0..300 {
        s.insert(k + i % 192, &[i as u8; 972]).unwrap();
    }
    drop(s);
    let mut s = open(7, false).unwrap();
    for i in 0..192 {
        let last = if i < 108 { i + 192 } else { i };
        assert_eq!(s.find(k + i).unwrap().unwrap(), vec![last as u8; 972]);
    }
    let cold = bytes(COLD, HOT - COLD).to_vec();
    let old_data = erases(HOT, HOT_HEAD);
    let old_journal = erases(HOT_HEAD, FLASH_END);
    let count = if std::env::var_os("NRFKEY_STRESS").is_some() {
        100_000u32
    } else {
        2_000
    };
    for i in 0u32..count {
        s.insert(counter, &i.to_le_bytes()).unwrap();
        if i % 10 == 0 {
            s.insert(pin, &[1]).unwrap();
            s.remove(pin).unwrap();
        }
    }
    let data = erases(HOT, HOT_HEAD) - old_data;
    let journal = erases(HOT_HEAD, FLASH_END) - old_journal;
    println!(
        "{count} counter updates plus PIN changes: {data} hot data erases, {journal} journal erases"
    );
    assert!(data > 0 && journal > 0);
    assert_eq!(bytes(COLD, HOT - COLD), cold);
    drop(s);
    let mut s = open(8, false).unwrap();
    assert_eq!(s.find(counter).unwrap().unwrap(), (count - 1).to_le_bytes());
    assert_eq!(s.find(pin).unwrap(), None);
    for i in 0..192 {
        s.remove(k + i).unwrap();
    }
    drop(s);
    assert_eq!(open(9, false).unwrap().iter().unwrap().count(), 1);
    // A rejected insertion must leave the cached count and digest intact.
    // Tombstones still occupy their keys, but reusing one needs no new slot.
    restore(&blank);
    let mut s = open(30, false).unwrap();
    for key in 1..=512 {
        s.insert(key, &[]).unwrap();
    }
    assert_eq!(
        s.insert(513, &[]),
        Err(Ctap2StatusCode::CTAP2_ERR_KEY_STORE_FULL)
    );
    s.remove(1).unwrap();
    assert!(s.insert(513, &[]).is_err());
    s.insert(1, b"reuse").unwrap();
    s.insert(pin, &[1]).unwrap();
    s.insert(counter, &[2; 4]).unwrap();
    drop(s);
    let s = open(31, false).unwrap();
    assert_eq!(s.find(1).unwrap().unwrap(), b"reuse");
    assert_eq!(s.iter().unwrap().count(), 514);
    drop(s);
    for len in [2100, 4000] {
        restore(&blank);
        let mut s = open(10, false).unwrap();
        let payload = vec![42; len];
        let mut full = false;
        for i in 0..100 {
            let res = s.insert(100 + i, &payload);
            if let Err(e) = res {
                assert_eq!(e, Ctap2StatusCode::CTAP2_ERR_KEY_STORE_FULL);
                assert!(i > 48);
                assert_eq!(s.find(100 + i).unwrap(), None);
                drop(s);
                let mut s = open(11, false).unwrap();
                assert_eq!(s.find(100).unwrap().unwrap(), payload);
                s.insert(pin, &[1]).unwrap();
                s.remove(100).unwrap();
                drop(s);
                assert_eq!(open(12, false).unwrap().find(100).unwrap(), None);
                println!("Cold capacity: {i} x {len} B. Hot pool and deletion still writable");
                full = true;
                break;
            }
        }
        assert!(full);
    }
}
