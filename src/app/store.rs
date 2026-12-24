use crate::flash::*;
use alloc::{boxed::Box, collections::BTreeMap, vec::Vec};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use opensk::{
    api::persist::{Persist, PersistIter},
    ctap::status_code::*,
};
use zeroize::Zeroizing;

const OVERHEAD: usize = 52;
const A: usize = STORAGE;
const B: usize = BANK_B;
const LEN: usize = BANK_LEN;
const MAGIC: u32 = KV_MAGIC;
const FULL: Ctap2StatusCode = Ctap2StatusCode::CTAP2_ERR_KEY_STORE_FULL;

// Generation committed last. Each record has a descriptor, payload and commit word.
pub struct Store {
    secret: Zeroizing<[u8; 32]>,
    prefix: [u8; 16],
    seq: u64,
    generation: u32,
    base: usize,
    pos: usize,
    index: BTreeMap<usize, (usize, usize)>,
}

impl Store {
    // Rebuild the index from the latest committed bank, stopping at an incomplete tail.
    pub fn open(secret: Zeroizing<[u8; 32]>, prefix: [u8; 16]) -> Self {
        let generation = |a| if rd(a) == MAGIC { rd(a + 4) } else { 0 };
        let base = if generation(B) > generation(A) { B } else { A };
        let generation = generation(base);
        assert!(generation > 0, "missing storage");

        let mut s = Self {
            secret,
            prefix,
            seq: 0,
            generation,
            base,
            pos: base + 8,
            index: BTreeMap::new(),
        };

        while s.pos + OVERHEAD <= base + LEN {
            let d = rd(s.pos);
            if d == u32::MAX {
                assert!(bytes(s.pos, base + LEN - s.pos).iter().all(|b| *b == 255));
                break;
            }
            if rd(s.pos + 4) == u32::MAX && d != 0 {
                s.pos = base + LEN;
                break;
            }

            assert_eq!(rd(s.pos + 4), !d);
            let key = (d & 65535) as usize;
            let len = (d >> 16) as usize;
            let end = s.pos + OVERHEAD + len.next_multiple_of(4);
            assert!(end <= base + LEN);
            if rd(end - 4) != 0 {
                assert!(bytes(end, base + LEN - end).iter().all(|b| *b == 255));
                s.pos = base + LEN;
                break;
            }

            let plain = Zeroizing::new(
                s.decrypt(key, s.pos, len)
                    .expect("credential authentication"),
            );
            if key == 65535 {
                assert_eq!(len, 2);
                s.index
                    .remove(&(u16::from_le_bytes([plain[0], plain[1]]) as usize));
            } else {
                s.index.insert(key, (s.pos, len));
            }
            s.pos = end;
        }
        s
    }

    fn aad(&self, addr: usize, d: u32) -> [u8; 12] {
        let mut a = [0; 12];
        a[..4].copy_from_slice(&self.generation.to_le_bytes());
        a[4..8].copy_from_slice(&(addr as u32).to_le_bytes());
        a[8..].copy_from_slice(&d.to_le_bytes());
        a
    }

    fn decrypt(&self, key: usize, addr: usize, len: usize) -> CtapResult<Vec<u8>> {
        let d = key as u32 | ((len as u32) << 16);
        let nonce: [u8; 24] = bytes(addr + 8, 24).try_into().unwrap();
        XChaCha20Poly1305::new((&*self.secret).into())
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: bytes(addr + 32, len + 16),
                    aad: &self.aad(addr, d),
                },
            )
            .map_err(|_| Ctap2StatusCode::CTAP2_ERR_VENDOR_HARDWARE_FAILURE)
    }

    fn append(&mut self, key: usize, value: &[u8]) {
        let d = key as u32 | ((value.len() as u32) << 16);
        let mut nonce = [0; 24];
        nonce[..16].copy_from_slice(&self.prefix);
        nonce[16..].copy_from_slice(&self.seq.to_le_bytes());
        self.seq = self.seq.checked_add(1).unwrap();
        let cipher = XChaCha20Poly1305::new((&*self.secret).into())
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: value,
                    aad: &self.aad(self.pos, d),
                },
            )
            .unwrap();

        program(self.pos, &d.to_le_bytes());
        program(self.pos + 4, &(!d).to_le_bytes());
        program(self.pos + 8, &nonce);
        program(self.pos + 32, &cipher);
        if key != 65535 {
            self.index.insert(key, (self.pos, value.len()));
        }
        self.pos += OVERHEAD + value.len().next_multiple_of(4);
        program(self.pos - 4, &[0; 4])
    }

    fn change(&mut self, k: usize, value: Option<&[u8]>) -> CtapResult<()> {
        if k >= 65535 || value.is_some_and(|v| v.len() >= 65535) {
            return Err(FULL);
        }
        let need = OVERHEAD + value.map_or(2, |v| v.len()).next_multiple_of(4);
        if self.pos + need <= self.base + LEN {
            if let Some(v) = value {
                self.append(k, v)
            } else {
                self.append(65535, &(k as u16).to_le_bytes());
                self.index.remove(&k);
            }
            return Ok(());
        }

        // Copy only live records and commit the new bank after the last write.
        let live: usize = self
            .index
            .iter()
            .filter(|(key, _)| **key != k)
            .map(|(_, (_, n))| OVERHEAD + n.next_multiple_of(4))
            .sum();
        if live + 8 + if value.is_some() { need } else { 0 } > LEN {
            return Err(FULL);
        }

        let base = if self.base == A { B } else { A };
        for a in (base..base + LEN).step_by(4096) {
            erase(a)
        }

        let mut new = Self {
            secret: self.secret.clone(),
            prefix: self.prefix,
            seq: self.seq,
            generation: self.generation.checked_add(1).unwrap(),
            base,
            pos: base + 8,
            index: BTreeMap::new(),
        };
        for (&key, &(addr, n)) in &self.index {
            if key != k {
                new.append(key, &Zeroizing::new(self.decrypt(key, addr, n)?))
            }
        }
        if let Some(v) = value {
            new.append(k, v)
        }

        program(
            base + 4,
            &rd(self.base + 4).checked_add(1).unwrap().to_le_bytes(),
        );
        program(base, &MAGIC.to_le_bytes());
        *self = new;
        Ok(())
    }
}

impl Persist for Store {
    fn find(&self, k: usize) -> CtapResult<Option<Vec<u8>>> {
        self.index
            .get(&k)
            .map(|&(a, n)| self.decrypt(k, a, n))
            .transpose()
    }

    fn insert(&mut self, k: usize, v: &[u8]) -> CtapResult<()> {
        self.change(k, Some(v))
    }

    fn remove(&mut self, k: usize) -> CtapResult<()> {
        if self.index.contains_key(&k) {
            self.change(k, None)
        } else {
            Ok(())
        }
    }

    fn iter(&self) -> CtapResult<PersistIter<'_>> {
        Ok(Box::new(self.index.keys().copied().map(Ok)))
    }
}
