#[allow(dead_code)]
#[path = "src/layout.rs"]
mod layout;

use layout::*;

fn main() {
    let boot = std::env::var_os("CARGO_FEATURE_BOOT").is_some();
    let slot_b = std::env::var_os("CARGO_FEATURE_SLOT_B").is_some();
    assert!(!(boot && slot_b));

    // Each slot links its vector table immediately after the signed header.
    let (origin, len) = if std::env::var_os("CARGO_FEATURE_STAGE0").is_some() {
        (0, BOOT)
    } else if boot {
        (BOOT + HEADER, REQUEST - BOOT - HEADER)
    } else {
        (
            (if slot_b { SLOT_B } else { SLOT_A }) + HEADER,
            SIZE - HEADER,
        )
    };

    let dir = std::env::var("OUT_DIR").unwrap();
    let memory = format!(
        "MEMORY {{ FLASH : ORIGIN = {origin}, LENGTH = {len}\n RAM : ORIGIN = 0x20000000, LENGTH = 0x3ff00 }}"
    );
    std::fs::write(format!("{dir}/memory.x"), memory).unwrap();

    println!("cargo:rustc-link-search={dir}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/layout.rs");
}
