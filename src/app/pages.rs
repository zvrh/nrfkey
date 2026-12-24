//! One bounded adapter per map. Use local offsets so no map can access
//! another map or a boot partition.
use crate::flash::*;
use alloc::boxed::Box;
use embedded_storage_async::nor_flash::{
    ErrorType, NorFlash, NorFlashErrorKind as Error, ReadNorFlash,
};
use sequential_storage::{
    cache::{Cache, Uncached, key_pointers::ArrayKeyPointers, page_states::ArrayPageStates},
    map::{MapConfig, MapStorage},
};

pub(super) struct Pages {
    base: usize,
    size: usize,
    trial: bool,
}

// One monomorphization for all maps. Cache the common 192 resident keys
// plus settings. Smaller pools use only the first entries.
const MAX_PAGES: usize = (COLD_HEAD - COLD) / PAGE;
type Pointers = Cache<ArrayPageStates<MAX_PAGES>, Uncached, ArrayKeyPointers<u16, 224>, u16>;
pub(super) type Map = MapStorage<u16, Pages, Pointers>;

pub(super) fn map(base: usize, end: usize, trial: bool) -> Box<Map> {
    assert!(base >= COLD && base < end && end <= FLASH_END && base.is_multiple_of(PAGE));
    let size = end - base;
    // MapConfig validates the local range, including the end alignment.
    assert!(size <= MAX_PAGES * PAGE);
    Box::new(MapStorage::new(
        Pages { base, size, trial },
        MapConfig::new(0..size as u32),
        Cache::new(ArrayPageStates::new(), Uncached, ArrayKeyPointers::new()),
    ))
}

impl Pages {
    fn checked(&self, off: u32, len: usize, alignment: usize) -> Result<usize, Error> {
        let off = off as usize;
        if off > self.size || len > self.size - off {
            return Err(Error::OutOfBounds);
        }
        if !off.is_multiple_of(alignment) || !len.is_multiple_of(alignment) {
            return Err(Error::NotAligned);
        }
        Ok(self.base + off)
    }
}

impl ErrorType for Pages {
    type Error = Error;
}

impl ReadNorFlash for Pages {
    const READ_SIZE: usize = 1;
    fn capacity(&self) -> usize {
        self.size
    }
    async fn read(&mut self, off: u32, buf: &mut [u8]) -> Result<(), Error> {
        let addr = self.checked(off, buf.len(), 1)?;
        buf.copy_from_slice(bytes(addr, buf.len()));
        Ok(())
    }
}

impl NorFlash for Pages {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = PAGE;
    async fn write(&mut self, off: u32, data: &[u8]) -> Result<(), Error> {
        let addr = self.checked(off, data.len(), 4)?;
        if self.trial || bytes(addr, data.len()).iter().any(|b| *b != 255) {
            return Err(Error::Other);
        }
        program(addr, data);
        Ok(())
    }
    async fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
        let len = to.checked_sub(from).ok_or(Error::OutOfBounds)? as usize;
        let start = self.checked(from, len, PAGE)?;
        if self.trial {
            return Err(Error::Other);
        }
        for a in (start..start + len).step_by(PAGE) {
            erase(a);
        }
        Ok(())
    }
}
