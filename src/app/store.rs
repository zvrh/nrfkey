//! Encrypted, physically separate hot and cold logs. sequential-storage
//! moves opaque values during GC, so authentication binds logical identity.
#[path = "pages.rs"]
mod pages;

use crate::flash::*;
use alloc::{boxed::Box, collections::BTreeMap, vec, vec::Vec};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, AeadInPlace, Payload},
};
use core::cell::RefCell;
use embassy_futures::block_on;
use opensk::{
    api::persist::{Persist, PersistIter, keys},
    ctap::status_code::*,
};
use pages::Map;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const FAULT: Ctap2StatusCode = Ctap2StatusCode::CTAP2_ERR_VENDOR_HARDWARE_FAILURE;
const FULL: Ctap2StatusCode = Ctap2StatusCode::CTAP2_ERR_KEY_STORE_FULL;
const MAX_VALUE: usize = 4000;
// One library scratch page plus space for appending tombstones even when
// every old key is still live. Tail fragmentation can reject large values earlier.
const COLD_LIMIT: usize = (COLD_HEAD - COLD) - 4 * PAGE;
const MAX_COLD_KEYS: usize = 512;

const PREFIX_LEN: usize = 1 + 24; // kind and nonce
const OVERHEAD: usize = PREFIX_LEN + 16; // plus authentication tag
const HEAD: u16 = u16::MAX;
const DELETE: u8 = 1;
const VALUE: u8 = 0;
const CHECKPOINT: u8 = 2;

// Journal digests require ascending key order.
const HOT_KEYS: [usize; 2] = [keys::PIN_FAILS, keys::GLOBAL_SIGNATURE_COUNTER];
const _: () = assert!(HOT_KEYS[0] < HOT_KEYS[1]);

fn footprint(raw_len: usize) -> usize {
    Map::item_overhead_size() as usize + (2 + raw_len).next_multiple_of(4)
}

fn hot(k: usize) -> bool {
    HOT_KEYS.contains(&k)
}

fn error(
    e: sequential_storage::Error<embedded_storage_async::nor_flash::NorFlashErrorKind>,
) -> Ctap2StatusCode {
    match e {
        sequential_storage::Error::FullStorage | sequential_storage::Error::ItemTooBig => FULL,
        _ => FAULT,
    }
}

struct Crypto {
    secret: Zeroizing<[u8; 32]>,
    prefix: [u8; 16],
    next: u64,
}

impl Crypto {
    fn aad(hot: bool, key: u16, kind: u8) -> [u8; 8] {
        let [lo, hi] = key.to_le_bytes();
        [b'N', b'K', b'V', 1, hot as u8, lo, hi, kind]
    }

    // The same counter covers both pools and their commit journals.
    fn seal(&mut self, hot: bool, key: u16, kind: u8, value: &[u8]) -> CtapResult<Vec<u8>> {
        let mut nonce = [0; 24];
        nonce[..16].copy_from_slice(&self.prefix);
        nonce[16..].copy_from_slice(&self.next.to_le_bytes());
        self.next = self.next.checked_add(1).ok_or(FAULT)?;
        let mut out = Vec::with_capacity(OVERHEAD + value.len());
        out.push(kind);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(value);
        let tag = XChaCha20Poly1305::new((&*self.secret).into())
            .encrypt_in_place_detached(
                &nonce.into(),
                &Self::aad(hot, key, kind),
                &mut out[PREFIX_LEN..],
            )
            .map_err(|_| FAULT)?;
        out.extend_from_slice(&tag);
        Ok(out)
    }

    fn decrypt(&self, hot: bool, key: u16, raw: &[u8]) -> CtapResult<Vec<u8>> {
        if !(OVERHEAD..=MAX_VALUE + OVERHEAD).contains(&raw.len()) {
            return Err(FAULT);
        }
        match (key, raw[0]) {
            (HEAD, CHECKPOINT) => (),
            (HEAD, _) => return Err(FAULT),
            (_, VALUE) => (),
            (_, DELETE) if raw.len() == OVERHEAD => (),
            _ => return Err(FAULT),
        }
        let nonce: [u8; 24] = raw[1..PREFIX_LEN].try_into().map_err(|_| FAULT)?;
        XChaCha20Poly1305::new((&*self.secret).into())
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: &raw[PREFIX_LEN..],
                    aad: &Self::aad(hot, key, raw[0]),
                },
            )
            .map_err(|_| FAULT)
    }
}

#[derive(Clone, Copy)]
struct Version {
    tag: [u8; 16],
    deleted: bool,
    bytes: u16,
}

impl Version {
    fn from_authenticated(raw: &[u8]) -> Self {
        let mut tag = [0; 16];
        tag.copy_from_slice(&raw[raw.len() - 16..]);
        Self {
            tag,
            deleted: raw[0] == DELETE,
            bytes: footprint(raw.len()) as u16,
        }
    }
}

type Index = BTreeMap<usize, Version>;

// Include tombstones. A CRC-filtered latest record must never silently
// resurrect an old credential or restore the default PIN retry count.
#[derive(Default)]
struct Summary {
    digest: [u8; 32],
    count: usize,
    bytes: usize,
}

impl Summary {
    fn build(index: &Index, pool: bool) -> Self {
        let mut hash = Sha256::new();
        hash.update([pool as u8]);
        let mut count = 0;
        let mut bytes = 0;
        let mut include = |key: usize, v: &Version| {
            hash.update((key as u16).to_le_bytes());
            hash.update(v.tag);
            count += 1;
            bytes += v.bytes as usize;
        };
        if pool {
            for key in HOT_KEYS {
                if let Some(v) = index.get(&key) {
                    include(key, v);
                }
            }
        } else {
            for (&key, v) in index {
                if !hot(key) {
                    include(key, v);
                }
            }
        }
        Self {
            digest: hash.finalize().into(),
            count,
            bytes,
        }
    }
}

struct Pool {
    data: RefCell<Box<Map>>,
    journal: Box<Map>,
    hot: bool,
    summary: Summary,
}

impl Pool {
    fn new(start: usize, journal: usize, end: usize, trial: bool) -> Self {
        Self {
            data: RefCell::new(pages::map(start, journal, trial)),
            journal: pages::map(journal, end, trial),
            hot: start == HOT,
            summary: Summary::default(),
        }
    }

    fn checkpoint(&mut self, crypto: &mut Crypto, state: &[u8], buf: &mut [u8]) -> CtapResult<()> {
        let raw = crypto.seal(self.hot, HEAD, CHECKPOINT, state)?;
        block_on(self.journal.store_item(buf, &HEAD, &raw.as_slice())).map_err(error)
    }

    fn mount(
        &mut self,
        crypto: &mut Crypto,
        index: &mut Index,
        buf: &mut [u8],
        trial: bool,
    ) -> CtapResult<()> {
        let mut iter = block_on(self.data.get_mut().fetch_all_items(buf)).map_err(error)?;
        while let Some((k, raw)) = block_on(iter.next::<&[u8]>(buf)).map_err(error)? {
            if k == HEAD || hot(k as usize) != self.hot {
                return Err(FAULT);
            }
            let _clear = Zeroizing::new(crypto.decrypt(self.hot, k, raw)?);
            index.insert(k as usize, Version::from_authenticated(raw));
            if !self.hot && index.len() > MAX_COLD_KEYS {
                return Err(FAULT);
            }
        }
        self.summary = Summary::build(index, self.hot);
        let state = self.summary.digest;
        let head = block_on(self.journal.fetch_item::<&[u8]>(buf, &HEAD)).map_err(error)?;
        let Some(raw) = head else {
            if self.summary.count != 0 {
                return Err(FAULT);
            }
            return Ok(());
        };
        let expected = crypto.decrypt(self.hot, HEAD, raw)?;
        match expected.len() {
            32 if expected[..] == state => Ok(()),
            64 if expected[..32] == state || expected[32..] == state => {
                // Reset during prepare/data/commit. Seal the observed outcome
                // before accepting new writes. Trials are always read-only.
                if !trial {
                    self.checkpoint(crypto, &state, buf)?;
                }
                Ok(())
            }
            _ => Err(FAULT),
        }
    }
}

pub struct Store {
    crypto: Crypto,
    cold: Pool,
    hot: Pool,
    index: Index,
    scratch: RefCell<Vec<u8>>,
    trial: bool,
    failed: bool,
}

impl Store {
    pub fn open(secret: Zeroizing<[u8; 32]>, prefix: [u8; 16], trial: bool) -> CtapResult<Self> {
        let mut crypto = Crypto {
            secret,
            prefix,
            next: 0,
        };
        let mut index = Index::new();
        let mut scratch = vec![0; PAGE];
        let mut cold = Pool::new(COLD, COLD_HEAD, HOT, trial);
        let mut hot = Pool::new(HOT, HOT_HEAD, FLASH_END, trial);
        cold.mount(&mut crypto, &mut index, &mut scratch, trial)?;
        hot.mount(&mut crypto, &mut index, &mut scratch, trial)?;
        Ok(Self {
            crypto,
            cold,
            hot,
            index,
            scratch: RefCell::new(scratch),
            trial,
            failed: false,
        })
    }

    fn change(&mut self, k: usize, value: Option<&[u8]>) -> CtapResult<()> {
        if self.failed || self.trial {
            return Err(FAULT);
        }
        if k >= HEAD as usize || value.is_some_and(|v| v.len() > MAX_VALUE) {
            return Err(FULL);
        }
        let previous = self.index.get(&k).copied();
        if value.is_none() && previous.is_none_or(|v| v.deleted) {
            return Ok(());
        }
        let pool = if hot(k) {
            &mut self.hot
        } else {
            &mut self.cold
        };
        if !pool.hot
            && let Some(v) = value
        {
            let used = pool.summary.bytes - previous.map_or(0, |item| item.bytes as usize);
            if (previous.is_none() && pool.summary.count >= MAX_COLD_KEYS)
                || used + footprint(OVERHEAD + v.len()) > COLD_LIMIT
            {
                return Err(FULL);
            }
        }
        let buf = self.scratch.get_mut();
        let key = k as u16;
        let kind = if value.is_some() { VALUE } else { DELETE };
        let raw = self
            .crypto
            .seal(pool.hot, key, kind, value.unwrap_or_default())?;
        let before = pool.summary.digest;
        self.failed = true;
        self.index.insert(k, Version::from_authenticated(&raw));
        let after = Summary::build(&self.index, pool.hot);
        let mut prepare = [0; 64];
        prepare[..32].copy_from_slice(&before);
        prepare[32..].copy_from_slice(&after.digest);
        pool.checkpoint(&mut self.crypto, &prepare, buf)?;
        let result =
            block_on(pool.data.get_mut().store_item(buf, &key, &raw.as_slice())).map_err(error);
        match result {
            Ok(()) => pool.summary = after,
            Err(FULL) => {
                if let Some(v) = previous {
                    self.index.insert(k, v);
                } else {
                    self.index.remove(&k);
                }
            }
            Err(e) => return Err(e),
        }
        let committed = pool.summary.digest;
        pool.checkpoint(&mut self.crypto, &committed, buf)?;
        self.failed = false;
        result
    }
}

impl Persist for Store {
    fn find(&self, k: usize) -> CtapResult<Option<Vec<u8>>> {
        if self.failed {
            return Err(FAULT);
        }
        let Some(version) = self.index.get(&k).filter(|v| !v.deleted) else {
            return Ok(None);
        };
        let pool = if hot(k) { &self.hot } else { &self.cold };
        let mut buf = self.scratch.borrow_mut();
        let key = k as u16;
        let raw = block_on(pool.data.borrow_mut().fetch_item::<&[u8]>(&mut buf, &key))
            .map_err(error)?
            .ok_or(FAULT)?;
        if raw.first() != Some(&VALUE) || !raw.ends_with(&version.tag) {
            return Err(FAULT);
        }
        self.crypto.decrypt(pool.hot, key, raw).map(Some)
    }

    fn insert(&mut self, k: usize, v: &[u8]) -> CtapResult<()> {
        self.change(k, Some(v))
    }
    fn remove(&mut self, k: usize) -> CtapResult<()> {
        self.change(k, None)
    }
    fn iter(&self) -> CtapResult<PersistIter<'_>> {
        if self.failed {
            return Err(FAULT);
        }
        Ok(Box::new(
            self.index
                .iter()
                .filter(|(_, v)| !v.deleted)
                .map(|(&k, _)| Ok(k)),
        ))
    }
}
