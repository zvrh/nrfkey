// After a torn commit, use the next erased word to avoid programming a word twice.
const ROOT_MAGIC: u32 = 0x3259454b;

fn initialize_storage(fill: impl FnOnce(&mut [u8])) -> Result<(), ()> {
    let valid = || hash(bytes(ROOT, 64)) == bytes(ROOT + 64, 48);
    let blank = |a, n| bytes(a, n).iter().all(|b| *b == 255);
    let mut commit = ROOT + 112;
    while commit < ROOT + PAGE {
        match rd(commit) {
            ROOT_MAGIC => return valid().then_some(()).ok_or(()),
            u32::MAX => break,
            partial if partial & ROOT_MAGIC == ROOT_MAGIC => commit += 4,
            _ => return Err(()),
        }
    }
    // Never reinitialize a root if any storage page has been written.
    if commit == ROOT + PAGE
        || !blank(commit, ROOT + PAGE - commit)
        || !blank(STORAGE, FLASH_END - STORAGE)
    {
        return Err(());
    }
    if !valid() {
        if commit != ROOT + 112 {
            return Err(());
        }
        if !blank(ROOT, PAGE) {
            erase(ROOT);
        }
        let mut secret = zeroize::Zeroizing::new([0u8; 64]);
        fill(&mut secret[..]);
        if secret[..32] == secret[32..] {
            return Err(());
        }
        program(ROOT, &secret[..]);
        program(ROOT + 64, &hash(&secret[..]));
        if !valid() {
            return Err(());
        }
    }
    program(commit, &ROOT_MAGIC.to_le_bytes());
    Ok(())
}
