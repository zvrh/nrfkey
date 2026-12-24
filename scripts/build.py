"""Build both application slots and the bootloader. Release builds require an SSH agent."""

import argparse
import os
import sys
from contextlib import closing, nullcontext
from pathlib import Path
from shutil import copyfile
from subprocess import check_output, run

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from paramiko import Agent

from tools import fw

TARGET = "thumbv7em-none-eabihf"
IMAGES = {
    "app": [],
    "app-b": ["--features", "slot-b"],
    "boot": ["--no-default-features", "--features", "boot"],
}


def compile_images(work, pub):
    checkout = Path("third_party/OpenSK")
    if not (checkout / ".git").exists():
        raise SystemExit("Run uv run scripts/setup.py first.")
    head = check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True)
    if head.strip() != Path("third_party/opensk.rev").read_text().strip():
        raise SystemExit("Unexpected OpenSK revision.")

    work.mkdir(parents=True, exist_ok=True)
    (work / "dev.pub").write_bytes(fw.public_text(pub))
    env = dict(os.environ, NRFKEY_PUBLIC_HEX=pub.hex())
    for name, flags in IMAGES.items():
        profile = "release" if name == "boot" else "application"
        run(
            [
                "cargo",
                "build",
                "--locked",
                "--profile",
                profile,
                "--target",
                TARGET,
                "--target-dir",
                "target",
                *flags,
            ],
            env=env,
            check=True,
        )
        elf = work / f"{name}.elf"
        copyfile(Path("target") / TARGET / profile / "nrfkey", elf)
        run(["rust-objcopy", "-O", "binary", elf, work / f"{name}.bin"], check=True)

    run(["rust-size", *(work / f"{n}.elf" for n in IMAGES)], check=True)
    for name in IMAGES:
        if pub not in (work / f"{name}.bin").read_bytes():
            raise RuntimeError(f"{name} does not contain the selected release key")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument(
        "--public-key", type=Path, help="Public key file (default: keys/dev.pub)"
    )
    source.add_argument(
        "--key-name",
        "--public-key-name",
        help="Exact SSH agent comment from ssh-add -L",
    )
    parser.add_argument(
        "--compile-only", action="store_true", help="Build without signing (default)"
    )
    parser.add_argument("--version", type=int, help="Release number")
    parser.add_argument("--security", type=int, help="Security floor")
    args = parser.parse_args()
    release = args.version is not None or args.security is not None
    if release and (
        args.compile_only
        or not all(x and 0 < x <= 0xFFFFFFFF for x in (args.version, args.security))
    ):
        parser.error(
            "Use both --version and --security (positive uint32) without --compile-only."
        )

    public = args.public_key.resolve() if args.public_key else ROOT / "keys/dev.pub"
    os.chdir(ROOT)
    work = Path("target/firmware")
    if release:
        name = f"release-{args.version}-{args.security}"
        out = Path("dist") / name
        if out.exists():
            parser.error(f"Release directory already exists: {out}")
    needs_agent = release or args.key_name is not None
    with closing(Agent()) if needs_agent else nullcontext() as agent:
        if args.key_name is not None:
            try:
                pub = fw.agent_public_key(agent, args.key_name)
            except ValueError as error:
                parser.error(str(error))
        else:
            if not public.is_file():
                parser.error(f"Missing verification key: {public}. See docs/build.md.")
            pub = fw.public_point(public.read_bytes())
        compile_images(work, pub)
        if not release:
            return

        bundle = fw.sign_bundle(
            agent,
            pub,
            args.version,
            args.security,
            (work / "app.bin").read_bytes(),
            (work / "app-b.bin").read_bytes(),
        )
    a, _ = fw.split_bundle(bundle, pub)
    factory = fw.factory((work / "boot.bin").read_bytes(), a, pub)
    out.mkdir(parents=True)
    (out / "dev.pub").write_bytes(fw.public_text(pub))
    (out / f"{name}.ab").write_bytes(bundle)
    (out / "factory.bin").write_bytes(factory)
    for image in IMAGES:
        for ext in ("elf", "bin"):
            filename = f"{image}.{ext}"
            copyfile(work / filename, out / filename)
    print(f"Release: {out}")


if __name__ == "__main__":
    main()
