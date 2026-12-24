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
        if b[0] == 2
            && n == 0
            && word(b, 4) as usize == self.next
            && self.next > HEADER
            && self.next == self.total
        {
            if hash(bytes(other(self.old.slot) + HEADER, self.total - HEADER))
                != payload_digest(&self.header, other(self.old.slot))
            {
                return None;
            }

            // Write the header last so an interrupted transfer cannot look complete.
            program(other(self.old.slot), &self.header);
            return Some(true);
        }

        if b[0] != 1
            || n == 0
            || n > 56
            || n % 4 != 0
            || word(b, 4) as usize != self.next
            || self.next + n > self.total
        {
            return None;
        }

        let data = &b[8..8 + n];
        if self.next < HEADER {
            self.header[self.next..self.next + n].copy_from_slice(data);
            if self.next + n == HEADER {
                // Verify the signature and match the approved header digest before erasing.
                let v = manifest(&self.header, other(self.old.slot))?;
                if v.id != self.expected || !allowed(self.old, v) {
                    return None;
                }
                self.total = HEADER + v.len;
                erase(other(self.old.slot));
            }
        } else {
            for i in (self.next..self.next + n).filter(|v| v % PAGE == 0) {
                erase(other(self.old.slot) + i)
            }
            program(other(self.old.slot) + self.next, data);
        }
        self.next += n;
        Some(false)
    }
}
