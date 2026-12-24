"""Prepare the Rust cross-compilation tools."""

import os
from pathlib import Path
from shutil import which
from subprocess import run

ROOT = Path(__file__).resolve().parents[1]


def main():
    os.chdir(ROOT)
    run(["rustup", "target", "add", "thumbv7em-none-eabihf"], check=True)
    run(["rustup", "component", "add", "llvm-tools-preview"], check=True)
    if not all(which(name) for name in ("rust-objcopy", "rust-size")):
        run(["cargo", "install", "cargo-binutils", "--locked"], check=True)


if __name__ == "__main__":
    main()
