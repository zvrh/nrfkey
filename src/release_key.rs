// Decode at compile time so neither the build nor the device needs a binary key file.
pub const RELEASE_KEY: &[u8; 97] = &{
    let mut hex = env!("NRFKEY_PUBLIC_HEX");
    let mut point = [0; 97];
    assert!(hex.len() == point.len() * 2);
    let mut i = 0;
    while i < point.len() {
        let (byte, rest) = hex.split_at(2);
        point[i] = match u8::from_str_radix(byte, 16) {
            Ok(value) => value,
            Err(_) => panic!("Invalid P-384 public key encoding"),
        };
        hex = rest;
        i += 1;
    }
    assert!(point[0] == 4);
    point
};
