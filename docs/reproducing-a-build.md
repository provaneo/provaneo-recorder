# Building the same file we published

A download is a file somebody else compiled. You can check its checksum and its
signature, and both tell you the file is the one this project published. Neither tells
you that the file came from the source you can read. The only thing that tells you that
is building it yourself and getting the same bytes.

**This page is a method and a record of what we measured. It is not a claim.** As of
v0.1.12 we cannot get two builds of one commit to agree, so nothing here promises that
following these steps gives you our bytes. Any claim on this page would be a workflow that
compares a rebuild against the published download and fails on a difference, named with
its digest, rather than a sentence.

## What we measured, and what is still unexplained

Three things were expected to decide the answer, and two of them did:

1. **The toolchain**, pinned in `rust-toolchain.toml`. A floating toolchain makes any such
   claim last until the compiler changes underneath it.
2. **The source path of the record format.** The workspace declares
   `receipt-core = { path = "../provaneo-receipt/crates/receipt-core" }`. That is outside
   the workspace, so the compiler is given an absolute path for it and the reader's panic
   locations land in the binary. Move the recorder's clone and the reader moves with it.
   You can see this in the published v0.1.8 Linux binary, which carries
   `/build/provaneo-recorder/provaneo-recorder/provaneo-receipt/crates/receipt-core/src/jcs.rs`
   and two more like it. The `/build` prefix is `--remap-path-prefix` working on the
   build machine's root; everything below it survived.
3. **The build directory**, for the same reason: one dependency's build script writes its
   own output directory into a parser it generates.

Run 51629049695 of the `reproducible` workflow is the measurement for the second of those:
two machines, two clone directories, four successful builds, and both pairs of binaries
different, by 4 bytes on Linux and 979 on Windows, which is about what those path strings
come to.

Then the part we cannot yet explain. Remapping all three paths, so that no absolute path
from the building machine survives anywhere in the binary, still gives two binaries that
differ: `655cd52e…` and `c364e498…`, 32 bytes apart, with the same strings packed in a
different order. Checked both ways: neither binary contains a path from the machine that
built it. So the build path is one cause and it is not the only one, and until the rest is
found there is nothing here to claim.

## The steps, as they stand

```
# 1. The toolchain the pin asks for, and a C library the binary can carry with it.
rustup target add x86_64-unknown-linux-musl
sudo apt-get install -y musl-tools        # or your system's equivalent

# 2. The source, at the tag you are checking, with the record format beside it at the
#    version that release's notes name.
mkdir ~/provaneo && cd ~/provaneo
git clone --branch v0.1.17 https://github.com/provaneo/provaneo-recorder
git clone --branch v0.1.16 https://github.com/provaneo/provaneo-receipt

# 3. Build.
cd provaneo-recorder
rm -rf /tmp/provaneo-build
CARGO_TARGET_DIR=/tmp/provaneo-build \
CC_x86_64_unknown_linux_musl=musl-gcc \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=musl-gcc \
  cargo build --release --locked -p recorder --target x86_64-unknown-linux-musl

# 4. Look at what you got.
sha256sum /tmp/provaneo-build/x86_64-unknown-linux-musl/release/provaneo-recorder
```

The reader clone is checked out at the tag the release pins, which is named in
`.github/workflows/release.yml`. Any other revision of the reader is a different build.

## If you can explain the remaining difference

That would be genuinely useful, and it is the thing standing between this page and a
claim. Open an issue with your `rustc --version`, your target, the two digests and
anything you found. We would rather publish somebody else's explanation than keep a
promise we cannot keep.
