# Building the same file we published

A download is a file somebody else compiled. You can check its checksum and its
signature, and both tell you the file is the one this project published. Neither tells
you that the file came from the source you can read. The only thing that tells you that
is building it yourself and getting the same bytes.

These steps do that for the Linux x86_64 download. Follow them and you should end up
with a binary whose SHA-256 matches the one in the table at the bottom of this page. The
Windows x86_64 download is compared the same way by the workflow; the steps below are
written for Linux because that is the one most people check.

## What is claimed, and what is not

Claimed, and checked on every run of the `reproducible` workflow: two different machines,
building the same commit in two different directories, produce the same binary, byte for
byte, for `x86_64-unknown-linux-musl` and for `x86_64-pc-windows-msvc`.

Not claimed: the two Arm downloads. They are not compared, because nothing here has
compared them yet. When they are, this page will say so and the workflow will be what
says it. The claim is stated per download rather than as one sentence about the release,
because a general sentence would cover two downloads nobody has checked.

Also not claimed: that the archive you download is reproducible. The claim is about the
binary inside it. The archives are made deterministically, with sorted entries and every
file stamped with the commit's own time, so that comparing two of them means something,
but what we check is the binary.

Three things decide whether your build matches, and all three are part of the method:

1. **The toolchain.** `rust-toolchain.toml` pins it. A floating toolchain would make this
   a claim that lasts until the compiler changes underneath us.
2. **The build directory.** It has to be `/tmp/provaneo-build`. This is the unobvious one:
   one dependency's build script writes its own output directory into a parser it
   generates, so the path you build at reaches the bytes of the binary. Measured, not
   assumed. Build somewhere else and you get a binary that works and does not match.
   This is a property of what this program depends on rather than of how carefully it is
   built: the receipt checker, built the same way out of a smaller dependency tree, needs
   no fixed directory because nothing in its tree writes a build path into what it
   produces. If you are comparing the two projects' instructions, that is the difference.
3. **The locked graph.** `--locked`, so the dependency versions are the ones in
   `Cargo.lock` and not whatever has been published since.

A fourth thing is already done for you: `.cargo/config.toml` in the repository passes
`--remap-path-prefix`, which keeps the building machine's own directory layout out of
panic messages. It changes the bytes, so a build that does not pass those flags will not
match. Building from a clone passes them without you doing anything, which is why they
are not a step above.

## The steps

```
# 1. The toolchain the pin asks for, and a C library the binary can carry with it.
rustup target add x86_64-unknown-linux-musl
sudo apt-get install -y musl-tools        # or your system's equivalent

# 2. The source, at the tag you are checking, with the record format beside it.
#    The format is a path dependency, so it has to be a sibling directory.
mkdir ~/provaneo && cd ~/provaneo
git clone --branch v0.1.9 https://github.com/provaneo/provaneo-recorder
git clone --branch v0.1.12 https://github.com/provaneo/provaneo-receipt

# 3. Build, at the fixed build directory.
cd provaneo-recorder
rm -rf /tmp/provaneo-build
CARGO_TARGET_DIR=/tmp/provaneo-build \
CC_x86_64_unknown_linux_musl=musl-gcc \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=musl-gcc \
  cargo build --release --locked -p recorder --target x86_64-unknown-linux-musl

# 4. Compare.
sha256sum /tmp/provaneo-build/x86_64-unknown-linux-musl/release/provaneo-recorder
```

The reader clone is checked out at the tag the release pins, which is named in
`.github/workflows/release.yml`. Any other revision of the reader is a different build.

## If it does not match

Tell us, and say which of the three above was different. A mismatch is interesting
whichever way it falls: either the method on this page is incomplete, which is ours to
fix, or something about your machine reaches the bytes and we would like to know what.
Open an issue with your `rustc --version`, your target, and the digest you got.

## Digests

| Release | What | SHA-256 of the binary |
| --- | --- | --- |
| v0.1.9 | `provaneo-recorder`, x86_64-unknown-linux-musl | filled in when v0.1.9 is published |
| v0.1.9 | `provaneo-recorder.exe`, x86_64-pc-windows-msvc | filled in when v0.1.9 is published |
