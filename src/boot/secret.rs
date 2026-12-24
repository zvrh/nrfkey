use zeroize::Zeroizing;

// Reserved RAM is excluded from both linkers. Never pass the root itself.
fn storage_key() {
    const MAGIC: u32 = 0x3259454b;
    if rd(ROOT + 112) != MAGIC {
        // Only a blank device may create a secret. Never silently replace a damaged key.
        assert!(bytes(ROOT, PAGE).iter().all(|v| *v == 255));
        assert!(
            bytes(STORAGE, FLASH_END - STORAGE)
                .iter()
                .all(|v| *v == 255)
        );
        // No Embassy HAL instance exists on this path; ownership ends before branching to app.
        let mut rng =
            embassy_nrf::rng::Rng::new_blocking(unsafe { embassy_nrf::peripherals::RNG::steal() });
        rng.set_bias_correction(true);
        let mut secret = Zeroizing::new([0u8; 64]);
        rng.blocking_fill_bytes(&mut secret[..]);
        assert_ne!(secret[..32], secret[32..]);
        program(ROOT, &secret[..]);
        program(ROOT + 64, &hash(&secret[..]));
        program(STORAGE + 4, &1u32.to_le_bytes());
        program(STORAGE, &KV_MAGIC.to_le_bytes());
        program(ROOT + 112, &MAGIC.to_le_bytes());
    }
    assert_eq!(hash(bytes(ROOT, 64)), bytes(ROOT + 64, 48));
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha384>::new(Some(bytes(ROOT + 32, 32)), bytes(ROOT, 32))
        .expand(b"NRFKey/storage/v2", &mut key[..])
        .unwrap();
    for (i, c) in key.chunks_exact(4).enumerate() {
        wr(MAIL + 4 * i, u32::from_le_bytes(c.try_into().unwrap()))
    }
}
