// Vendor HID, one image per boot. Fixed 64-byte reports, explicit offset and length.
struct Transfer {
    expected: [u8; 48],
    header: [u8; HEADER],
    next: usize,
    total: usize,
    old: Image,
}

impl Transfer {
    fn new(expected: [u8; 48], old: Image) -> Self {
        Self {
            expected,
            header: [0; HEADER],
            next: 0,
            total: HEADER,
            old,
        }
    }

    // None rejects the report. Some(false) requests more data. Some(true) completes the image.
    fn push(&mut self, b: &[u8; 64]) -> Option<bool> {
        let n = b[1] as usize;
        if word(b, 4) as usize != self.next {
            return None;
        }
        let slot = other(self.old.slot);
        if b[0] == 2 {
            if n != 0 || self.next <= HEADER || self.next != self.total {
                return None;
            }
            if hash(bytes(slot + HEADER, self.total - HEADER)) != payload_digest(&self.header, slot)
            {
                return None;
            }

            // Write the header last so an interrupted transfer cannot look complete.
            program(slot, &self.header);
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
                let v = manifest(&self.header, slot)?;
                if v.id != self.expected || !allowed(self.old, v) {
                    return None;
                }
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
