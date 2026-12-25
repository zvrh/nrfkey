use p384::ecdsa::{Signature, VerifyingKey, signature::hazmat::PrehashVerifier};
use sha2::{Digest, Sha384};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Image {
    slot: usize,
    security: u32,
    len: usize,
    id: [u8; 48],
}

fn word(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn hash(b: &[u8]) -> [u8; 48] {
    Sha384::digest(b).into()
}

const SIGNED: usize = 200;

fn payload_digest(header: &[u8], slot: usize) -> &[u8] {
    let start = match slot {
        SLOT_A => 32,
        SLOT_B => 88,
        BOOT => 144,
        _ => unreachable!(),
    };
    &header[start..start + 48]
}

// The selector routes the transfer. Only the physical slot determines which
// signed descriptor is authoritative, even when both payloads have equal sizes.
fn manifest(b: &[u8], slot: usize) -> Option<Image> {
    if b.len() != HEADER
        || &b[..8] != b"NRFKZIP1"
        || &b[16..24] != b"NRFK5284"
        || word(b, 8) == 0
        || word(b, 12) == 0
        || word(b, APP_VERSION) == 0
        || word(b, BOOT_VERSION) == 0
        || !matches!(slot, SLOT_A | SLOT_B | BOOT)
        || word(b, SELECTOR) as usize != slot
        || b[SELECTOR + 4..].iter().any(|x| *x != 0)
    {
        return None;
    }

    for (offset, base) in [(24, SLOT_A), (80, SLOT_B), (136, BOOT)] {
        let len = word(b, offset + 4) as usize;
        if word(b, offset) as usize != base
            || !(8..=SIZE - HEADER).contains(&len)
            || (base == BOOT && len > REQUEST - BOOT - HEADER)
            || !len.is_multiple_of(4)
        {
            return None;
        }
    }

    VerifyingKey::from_sec1_bytes(crate::release_key::RELEASE_KEY)
        .ok()?
        .verify_prehash(
            &hash(&b[..SIGNED]),
            &Signature::from_slice(&b[SIGNED..SELECTOR]).ok()?,
        )
        .ok()?;
    Some(Image {
        slot,
        security: word(b, 12),
        len: word(
            b,
            match slot {
                SLOT_A => 28,
                SLOT_B => 84,
                _ => 140,
            },
        ) as usize,
        id: hash(b),
    })
}

fn image(a: usize) -> Option<Image> {
    let h = bytes(a, HEADER);
    let v = manifest(h, a)?;
    if !valid_vectors(v) || hash(bytes(a + HEADER, v.len)) != payload_digest(h, a) {
        return None;
    }
    Some(v)
}

fn valid_vectors(v: Image) -> bool {
    let a = v.slot;
    let sp = rd(a + HEADER);
    let pc = rd(a + HEADER + 4) as usize;
    (0x20000008..=0x2003ff00).contains(&sp)
        && sp.is_multiple_of(8)
        && pc % 2 == 1
        && (a + HEADER..a + HEADER + v.len).contains(&pc)
}

// Validate both the initial transfer and every trial against the installed BOOT.
fn compatible(old: Image, h: &[u8], boot_update: bool) -> bool {
    let [release, security, boot, app, pending] = release_status(rd, old.slot);
    if word(h, 12) < security || word(h, 8) < release.max(pending) || word(h, APP_VERSION) < app {
        return false;
    }
    if boot_update {
        return word(h, BOOT_VERSION) > boot && word(h, 8) > release.max(pending);
    }
    // When a BOOT update is waiting for APP, require the very same signed manifest.
    word(h, BOOT_VERSION) == boot
        && (pending == 0 || h[..SIGNED] == *bytes(BOOT, SIGNED))
        && (word(h, 8) > release || h[..SIGNED] == *bytes(old.slot, SIGNED))
}

fn allowed(old: Image, new: Image) -> bool {
    new.slot != old.slot
        && new.security >= old.security
        && compatible(old, bytes(new.slot, HEADER), false)
}

// One logical snapshot. The alternate page exists only for power-safe replacement.
// 0 generation, 4 phase, 8 confirmed manifest digest, 56 candidate digest, 104 SHA384, 152 commit.
const STABLE: u32 = 1;
const PENDING: u32 = 2;
const TESTING: u32 = 3;

#[derive(Clone, Copy)]
struct State {
    addr: usize,
    seq: u32,
    phase: u32,
    old: [u8; 48],
    new: [u8; 48],
}

fn snapshot(a: usize) -> Option<State> {
    if rd(a + 152) != 0x334b534e || hash(bytes(a, 104)) != bytes(a + 104, 48) {
        return None;
    }
    Some(State {
        addr: a,
        seq: rd(a),
        phase: rd(a + 4),
        old: bytes(a + 8, 48).try_into().ok()?,
        new: bytes(a + 56, 48).try_into().ok()?,
    })
}

// Verify the committed replacement before erasing the previous snapshot.
fn save(s: State, phase: u32, old: [u8; 48], new: [u8; 48]) -> State {
    let dst = if s.addr == STATE { STATE + PAGE } else { STATE };
    erase(dst);

    let mut buf = [0u8; 104];
    buf[..4].copy_from_slice(&s.seq.checked_add(1).unwrap().to_le_bytes());
    buf[4..8].copy_from_slice(&phase.to_le_bytes());
    buf[8..56].copy_from_slice(&old);
    buf[56..].copy_from_slice(&new);

    program(dst, &buf);
    program(dst + 104, &hash(&buf));
    program(dst + 152, &0x334b534eu32.to_le_bytes());

    let result = snapshot(dst).unwrap();
    erase(s.addr);
    result
}

fn state() -> State {
    if let Some(s) = [snapshot(STATE), snapshot(STATE + PAGE)]
        .into_iter()
        .flatten()
        .max_by_key(|s| s.seq)
    {
        return s;
    }
    panic!("missing security state")
}

fn other(slot: usize) -> usize {
    match slot {
        SLOT_A => SLOT_B,
        SLOT_B => SLOT_A,
        _ => panic!(),
    }
}

// Only a digest committed by the bootloader can select a bootable slot.
// Never fall back to an arbitrary signed image by scanning version numbers.
fn confirmed(s: State) -> Image {
    let addr = [SLOT_A, SLOT_B]
        .into_iter()
        .find(|&a| hash(bytes(a, HEADER)) == s.old)
        .unwrap();
    image(addr).unwrap()
}

// Persist TESTING before jumping so a reset without confirmation restores the old slot.
fn install(s: State, confirm: bool) -> (State, Image, bool) {
    let old = confirmed(s);
    match s.phase {
        STABLE => (s, old, false),
        PENDING | TESTING => {
            let candidate = image(other(old.slot)).filter(|v| v.id == s.new && allowed(old, *v));
            if let Some(new) = candidate {
                if s.phase == PENDING {
                    return (save(s, TESTING, s.old, s.new), new, true);
                }

                if confirm {
                    return (save(s, STABLE, s.new, [0; 48]), new, false);
                }
            }
            (save(s, STABLE, s.old, [0; 48]), old, false)
        }
        _ => panic!("invalid boot phase"),
    }
}
