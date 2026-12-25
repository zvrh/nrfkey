// Vendor HID, one image per boot. Fixed 64-byte reports, explicit offset and length.
struct Transfer {
    expected: [u8; 48],
    header: [u8; HEADER],
    next: usize,
    total: usize,
    old: Image,
    boot: bool,
    signed: Option<Image>,
    committed: bool,
}

impl Transfer {
    fn new(expected: [u8; 48], old: Image) -> Self {
        Self {
            expected,
            header: [0; HEADER],
            next: 0,
            total: HEADER,
            old,
            boot: false,
            signed: None,
            committed: false,
        }
    }

    // Only this DFU session may reuse install()'s ACL-protected current image
    // and the signed header bound to the Flash digest checked at commit.
    // Both resets still run image() independently before executing either slot.
    fn prepare(self, s: State) -> Option<State> {
        let new = self.signed?;
        if !self.committed
            || self.boot
            || s.phase != STABLE
            || self.old.id != s.old
            || hash(bytes(self.old.slot, HEADER)) != s.old
            || new.slot != other(self.old.slot)
            || new.id != self.expected
            || hash(bytes(new.slot, HEADER)) != new.id
            || !valid_vectors(new)
            || !allowed(self.old, new)
        {
            return None;
        }
        Some(save(s, PENDING, s.old, new.id))
    }

    // None rejects the report. Some(false) requests more data. Some(true) completes the image.
    fn push(&mut self, b: &[u8; 64]) -> Option<bool> {
        let n = b[1] as usize;
        if self.committed || b[2..4] != [0, 0] || word(b, 4) as usize != self.next {
            return None;
        }
        let slot = other(self.old.slot);
        if b[0] == 2 {
            if n != 0 || self.next <= HEADER || self.next != self.total {
                return None;
            }
            let digest = payload_digest(&self.header, if self.boot { BOOT } else { slot });
            if hash(bytes(slot + HEADER, self.total - HEADER)) != digest {
                return None;
            }

            if self.boot {
                let sp = rd(slot + HEADER);
                let pc = rd(slot + HEADER + 4) as usize;
                if !(0x20000008..=0x2003ff00).contains(&sp)
                    || !sp.is_multiple_of(8)
                    || pc % 2 != 1
                    || !(BOOT + HEADER..BOOT + self.total).contains(&pc)
                {
                    return None;
                }
            }
            // Write the header last so an interrupted transfer cannot look complete.
            program(slot, &self.header);
            self.committed = true;
            return Some(true);
        }

        let end = self.next + n;
        if b[0] != 1 || !(1..=56).contains(&n) || !n.is_multiple_of(4) || end > self.total {
            return None;
        }

        let data = &b[8..8 + n];
        if self.next < HEADER {
            self.header[self.next..end].copy_from_slice(data);
            if end == HEADER {
                // Verify the signature and match the approved header digest before erasing.
                self.boot = word(&self.header, SELECTOR) as usize == BOOT;
                let v = manifest(&self.header, if self.boot { BOOT } else { slot })?;
                if v.id != self.expected || !compatible(self.old, &self.header, self.boot) {
                    return None;
                }
                self.signed = Some(v);
                self.total = HEADER + v.len;
                erase(slot);
            }
        } else {
            // A report can enter at most one new page. The end is exclusive.
            let boundary = self.next.next_multiple_of(PAGE);
            if boundary < end {
                erase(slot + boundary);
            }
            program(slot + self.next, data);
        }
        self.next = end;
        Some(false)
    }
}
