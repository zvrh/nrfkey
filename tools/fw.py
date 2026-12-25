"""NrfKey image format and SSH agent signing. Only public keys enter this tool."""

import json
from base64 import b64decode
from hashlib import sha384
from io import BytesIO
from struct import pack, unpack_from
from zipfile import ZIP_DEFLATED, ZipFile

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric import ec, utils

SLOTS = (0x20000, 0x60000)
HEADER = 512
MAX_BODY = 0x40000 - HEADER
BOOT = 0x9000
REQUEST = 0x1C000
MAGIC = b"NRFKZIP1"
BOARD = b"NRFK5284"
SIGNED = 200
SELECTOR = SIGNED + 96


def public_point(data):
    """Normalize SEC1, OpenSSL public PEM or OpenSSH public keys."""
    if not data.startswith(b"\x04"):
        data = data.removeprefix(b"\xef\xbb\xbf").strip()
    if data.startswith(b"-----BEGIN PUBLIC KEY-----"):
        key = ser.load_pem_public_key(data)
    elif data.startswith(b"ecdsa-"):
        if len(data.splitlines()) != 1:
            raise ValueError("Provide exactly one OpenSSH public key")
        key = ser.load_ssh_public_key(data)
    else:
        if len(data) != 97 or data[0] != 4:
            raise ValueError("Expected a P-384 public key")
        key = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), data)
    if not isinstance(key, ec.EllipticCurvePublicKey) or not isinstance(
        key.curve, ec.SECP384R1
    ):
        raise TypeError("Expected a P-384 public key")
    return key.public_bytes(ser.Encoding.X962, ser.PublicFormat.UncompressedPoint)


def public_text(pub):
    """Emit one OpenSSH public key without any local identity comment."""
    key = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), pub)
    return key.public_bytes(ser.Encoding.OpenSSH, ser.PublicFormat.OpenSSH) + b"\n"


def agent_public_key(agent, name):
    """Use the same agent connection for name lookup and release signing."""
    if not name.strip():
        raise ValueError("Specify a nonempty SSH key comment.")
    matches = [key for key in agent.get_keys() if key.comment == name]
    if not matches:
        raise ValueError(f"No agent identity named {name!r}. Check ssh-add -L.")
    if len(matches) != 1:
        raise ValueError(
            f"Multiple identities named {name!r}. Use --public-key instead."
        )
    key = matches[0]
    if key.get_name() != "ecdsa-sha2-nistp384":
        raise ValueError(f"Agent identity {name!r} is not an ECDSA P-384 key.")
    point = public_point(f"{key.get_name()} {key.get_base64()}".encode("ascii"))
    print(f"Selected SSH identity {name!r}: {key.fingerprint}", flush=True)
    return point


def agent_identity(agent, pub):
    blob = b64decode(public_text(pub).split()[1])
    for identity in agent.get_keys():
        if identity.asbytes() == blob:
            return identity
    raise RuntimeError(
        "Matching P-384 identity unavailable. Check the SSH agent, unlock it and compare ssh-add -L."
    )


def signature(identity, header):
    from paramiko import Message

    # SSH signs the original bytes. Passing a digest here would hash twice.
    response = Message(bytes(identity.sign_ssh_data(header)))
    if response.get_text() != "ecdsa-sha2-nistp384":
        raise ValueError("Unexpected SSH signature algorithm")
    pair = Message(response.get_binary())
    raw = b"".join(pair.get_mpint().to_bytes(48, "big") for _ in range(2))
    if response.get_remainder() or pair.get_remainder():
        raise ValueError("Unexpected trailing SSH signature data")
    return raw


def check_payload(payload, slot):
    if not 8 <= len(payload) <= MAX_BODY or len(payload) % 4:
        raise ValueError("Invalid payload length")
    sp, pc = unpack_from("<II", payload)
    if not (
        0x20000008 <= sp <= 0x2003FF00
        and sp % 8 == 0
        and slot + HEADER <= pc < slot + HEADER + len(payload)
        and pc % 2
    ):
        raise ValueError("Incompatible vector table")


def versions(package):
    version = package["version"]
    major, minor, patch = map(int, version.split("."))
    if not (
        0 <= major <= 255
        and 0 <= minor <= 255
        and 0 <= patch <= 65535
        and version == f"{major}.{minor}.{patch}"
    ):
        raise ValueError("Expected major.minor.patch (8/8/16 bits)")
    meta = package["metadata"]["firmware"]
    values = (
        major << 24 | minor << 16 | patch,
        meta["security-version"],
        meta["app-version"],
        meta["boot-version"],
    )
    if not all(type(x) is int and 0 < x <= 0xFFFFFFFF for x in values):
        raise ValueError("All versions must be positive uint32")
    return values


def sign_release(agent, pub, package, a, b, boot):
    release, security, app_version, boot_version = versions(package)
    manifest = pack("<8sII8s", MAGIC, release, security, BOARD)
    meta = {
        "format": 1,
        "device": "nrfkey",
        "chip": "nrf52840",
        "version": package["version"],
        "security_version": security,
        "app_version": app_version,
        "boot_version": boot_version,
        "images": {},
    }
    files = {}
    for name, base, data in zip(
        ("app-a.bin", "app-b.bin", "boot.bin"), (*SLOTS, BOOT), (a, b, boot)
    ):
        body = data + b"\xff" * (-len(data) % 4)
        check_payload(body, base)
        if pub not in body or (base == BOOT and len(body) + HEADER > REQUEST - BOOT):
            raise ValueError(f"Invalid size or signing identity in {name}")
        digest = sha384(body).digest()
        meta["images"][name] = {
            "address": base,
            "size": len(body),
            "sha384": digest.hex(),
        }
        manifest += pack("<II", base, len(body)) + digest
        files[name] = body
    manifest += pack("<II", app_version, boot_version)
    assert len(manifest) == SIGNED
    raw = signature(agent_identity(agent, pub), manifest)
    sig = utils.encode_dss_signature(
        int.from_bytes(raw[:48], "big"), int.from_bytes(raw[48:], "big")
    )
    ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP384R1(), pub).verify(
        sig, manifest, ec.ECDSA(hashes.SHA384())
    )
    out = BytesIO()
    with ZipFile(out, "w", compression=ZIP_DEFLATED) as archive:
        archive.writestr("manifest.json", json.dumps(meta, indent=2))
        archive.writestr("manifest.sig", raw)
        for name, body in files.items():
            archive.writestr(name, body)
    images = tuple(
        (manifest + raw + pack("<I", base)).ljust(HEADER, b"\0") + body
        for base, body in zip((*SLOTS, BOOT), files.values())
    )
    return out.getvalue(), images


def factory(stage0, boot, image):
    if not 8 <= len(stage0) <= BOOT or len(boot) > REQUEST - BOOT:
        raise ValueError("Boot size")
    record = pack("<II", 1, 1) + sha384(image[:HEADER]).digest() + bytes(48)
    record += sha384(record).digest() + b"NSK3"
    prefix = stage0.ljust(BOOT, b"\xff") + boot
    return (prefix.ljust(0x1E000, b"\xff") + record).ljust(0x20000, b"\xff") + image
