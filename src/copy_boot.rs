// Only BOOT can commit a request. Bind the source address and length to the
// exact authenticated bytes. Keep the source intact until readback succeeds.
const COPY_MAGIC: u32 = 0x42555044;

fn copy_digest(slot: usize, n: usize) -> [u8; 48] {
    Sha384::new()
        .chain_update((slot as u32).to_le_bytes())
        .chain_update((n as u32).to_le_bytes())
        .chain_update(bytes(slot, n))
        .finalize()
        .into()
}

fn request_copy(slot: usize, n: usize) {
    erase(REQUEST);
    program(REQUEST, &(slot as u32).to_le_bytes());
    program(REQUEST + 4, &(n as u32).to_le_bytes());
    program(REQUEST + 8, &copy_digest(slot, n));
    program(REQUEST + 56, &COPY_MAGIC.to_le_bytes());
}

#[allow(dead_code)]
fn resume_copy() {
    if rd(REQUEST + 56) != COPY_MAGIC {
        return;
    }
    let slot = rd(REQUEST) as usize;
    let n = rd(REQUEST + 4) as usize;
    if !matches!(slot, SLOT_A | SLOT_B)
        || !(HEADER + 8..=REQUEST - BOOT).contains(&n)
        || !n.is_multiple_of(4)
        || copy_digest(slot, n) != bytes(REQUEST + 8, 48)
    {
        // A torn marker erase can only follow a complete, verified copy.
        return;
    }
    for offset in (0..n).step_by(PAGE) {
        let size = PAGE.min(n - offset);
        let page = bytes(slot + offset, size);
        if bytes(BOOT + offset, size) != page {
            erase(BOOT + offset);
            program(BOOT + offset, page);
        }
    }
    assert!(bytes(BOOT, n) == bytes(slot, n));
    erase(REQUEST);
}
