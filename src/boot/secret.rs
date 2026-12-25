use zeroize::Zeroizing;

// Reserved RAM is excluded from both linkers. Never pass the root itself.
fn storage_key() {
    initialize_storage(|secret| {
        // No HAL instance exists yet. Ownership ends before branching to app.
        let mut rng =
            embassy_nrf::rng::Rng::new_blocking(unsafe { embassy_nrf::peripherals::RNG::steal() });
        rng.set_bias_correction(true);
        rng.blocking_fill_bytes(secret);
    })
    .expect("invalid root or provisioning state");
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha384>::new(Some(bytes(ROOT + 32, 32)), bytes(ROOT, 32))
        .expand(b"NrfKey/storage/v2", &mut key[..])
        .unwrap();
    write_mail(&key);
}
