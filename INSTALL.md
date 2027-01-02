# Installing the recorder

Four ways in, in the order most people want them. Whichever you choose, the recorder
will refuse to start until you have stated two things: what happens when policy cannot be
evaluated, and which receipts are lost if the spool fills. Both are in `recorder.toml` and
neither has a default.

## 1. The package

If you already have Node and npm, this is one command. It wants Node 18.17.0 or newer.

```
npm install -g provaneo-recorder
npm root -g
provaneo-recorder --version
```

Four platform packages carry the binary and no more: Linux on Intel and on Arm, Windows
on Intel and on Arm. **There is no Mac package in this release**, which is the same
coverage the archives have; on a Mac, use section 3 and build from source. Installing
the package on a Mac succeeds and then tells you the same thing the first time you run
it, because the binary for that machine was never published.

The examples travel with it, the echo server the README's step 1 points at included. They
sit inside the installed package rather than beside a binary you unpacked, in the folder
that `npm root -g` prints.

Be plain about one difference before you choose. The checksums and the sigstore signature
this project publishes cover the release archives, not the package; the package carries
npm's own registry signature. So there are two reasons to take the archive in section 2
instead: it needs nothing installed at all, and it is the route our published checksums
and signature cover.

## 2. A release archive

Download the archive for your machine from the releases page, unpack it, and run the
binary. It needs nothing installed.

```
tar -xzf provaneo-recorder-v0.1.18-linux-x86_64.tar.gz
cd provaneo-recorder-v0.1.18-linux-x86_64
./provaneo-recorder --version
```

The Linux archives carry their own C library, so they start on an old distribution as
readily as a new one. The x86-64 one is run on eight server systems after every release,
as it is downloaded rather than as it is built: Ubuntu 24.04 and 22.04, Debian 13 and 12,
Rocky 9, AlmaLinux 9, Amazon Linux 2023 and Alpine. The arm64 one is built the same way
and the build refuses it if it asks for a loader or a shared library, but it is not
run on those eight. Up to and including v0.1.5 they did
not, and would not start on six of those eight. On Alpine the old archive failed with
`provaneo-recorder: not found`, which reads like a missing file and is really a missing C
library; if you see that from an older archive, take this one.

Carrying its own C library costs one thing, and it touches nothing in recording, checking
or reading. A static Linux binary does not read `/etc/nsswitch.conf`, so a hostname that
your machine resolves through LDAP, SSSD or mDNS will not resolve for it. Only `ship` and
`anchor` reach the network at all, so this matters only if the address you send to is one
of those names rather than ordinary DNS.

On Windows, unzip and run `provaneo-recorder.exe` from a terminal. It is not code signed,
so double-clicking it shows an unknown publisher warning; running it from a terminal does
not. On a Windows machine with an ARM processor, such as a Snapdragon laptop, take
`windows-arm64` rather than `windows-x86_64`. The v0.1.4 archive of that name was
downloaded from the releases page, checksum-verified and run natively on Windows on ARM,
through setup, recording and checking. No app was involved in that run, and this release's
own archive is built the same way on a machine of the same kind.

**There is no Mac archive in this release, and no Mac package either.** GitHub gave this
organisation an Intel Mac when v0.1.4 was built and then refused one twice, so 0.1.18
carries Linux and Windows only rather than waiting for a machine nobody will promise. On a
Mac, build from source as in section 3. It works on both chips.

This page used to offer v0.1.4, the last release that carried Mac archives, as the other
route. It no longer does, and the reason is worth stating rather than hiding: v0.1.4 is
twelve releases back and predates behaviour every page here describes in the present
tense, so a reader sent there gets a program that disagrees with the instructions beside
it. Its Apple-chip archive was also cross-built on an Intel Mac and nobody ever ran it.
The package says the same thing when it cannot find a binary for a Mac, and this page
agreeing with it is the point.

**What we have run, and what we have not.** Every archive in this release is built on a
machine of its own kind, and the release workflow runs that binary before packaging it: it
prints its version and refuses a configuration with no fail mode, or the release fails.
Nothing here is cross-built, which is one plain gain from having no Mac leg: in 0.1.4 the
Apple-chip archive was the single file nobody could execute.

Check what you downloaded before you run it:

```
sha256sum -c SHA256SUMS
```

Beside the archives on the release page there is a parts list,
`provaneo-recorder-<version>-sbom.cdx.json`: every dependency in the build, with its
version, its licence and where it came from, in CycloneDX form so that the usual tools can
read it. It is there so you can answer a question about what is inside this binary, such as
whether an advisory touches you, without cloning anything or asking us. It is covered by the
checksums like every other file.

The checksums file is signed by the release workflow through its own identity, and the
signature sits beside it on the release page as `SHA256SUMS.sigstore.json`. To check it you
need [cosign](https://docs.sigstore.dev/) or the sigstore CLI. Note what that signature
covers: the list of checksums, not each archive directly, so it tells you the list came
from our release workflow and `sha256sum -c` ties your download to that list.

Both of those tell you the file is the one we published. Neither tells you it came from
the source you can read. For that you would build it yourself and compare, and
[docs/reproducing-a-build.md](docs/reproducing-a-build.md) has the steps. Read what it
says first: two builds of one commit still differ here for a reason we have not found, so
that page is a method and a record of what we measured, and this release claims nothing
about rebuilding it.

## 3. From source

Fine anywhere, and the only route on a Mac of either kind. It takes a Rust toolchain and
about two minutes.

The record's shape lives in its own repository and is a path dependency, so clone both
side by side:

```
git clone https://github.com/provaneo/provaneo-receipt
git clone https://github.com/provaneo/provaneo-recorder
cd provaneo-recorder
cargo build --release
./target/release/provaneo-recorder --version
```

## 4. A container image

An image is built for each release at `ghcr.io/provaneo/provaneo-recorder`. It is not
something to use: the package is not readable without a GitHub login, and nobody here has
run it. Use the archive or build from source. The shape of it, for completeness:

```
docker run --rm ghcr.io/provaneo/provaneo-recorder:latest --version
```

The image has no shell and no package manager, and no default command. Mount your
configuration and your key, and name the subcommand yourself:

```
docker run --rm \
  -v "$PWD/recorder.toml:/etc/provaneo/recorder.toml:ro" \
  -v "$PWD/keys:/etc/provaneo/keys:ro" \
  -v provaneo-spool:/var/lib/provaneo \
  ghcr.io/provaneo/provaneo-recorder:latest \
  ship --config /etc/provaneo/recorder.toml --follow
```

## Getting started

The README's five-step path is the shortest route and it is the one to follow first. In
short:

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder tap --config recorder.toml -- node your-mcp-server.mjs
provaneo-recorder verify
provaneo-recorder read
```

`verify` prints the checks as an engineer wants them. `read` prints the same receipt and
the same checks in sentences, for anybody who does not read hashes.

`init` writes the signing key, the trust root and `recorder.toml` into the folder you give
it, defaulting to the current one. Run it without the two choice flags and it explains both
choices and stops, because neither has a default anywhere in this product. `--for` names
the person the agent acts for, which the recorder records and does not verify; without it
receipts say nobody was named.

Every path inside `recorder.toml` is read as relative to that file, so the folder keeps
working when the recorder is started from somewhere else, as a service is.

If you would rather assemble a folder by hand, or you already have a key, the pieces `init`
uses are also separate commands:

```
provaneo-recorder keygen --out keys/tenant
provaneo-recorder trust-root --public-key keys/tenant.public.json \
    --key-id <your tenant>/2026-12 \
    --not-before 2026-12-01T00:00:00Z --not-after 2027-03-01T00:00:00Z \
    --out trust-root.json
provaneo-recorder validate --config recorder.toml
```

`validate` prints what the configuration chose and exits without recording anything.

## Running it as a service

A long-running tap should use `--quiet`, which keeps the warnings and the summary but
stops a line being printed for every receipt.

Shipping is a second process. On Linux, two units:

```ini
# /etc/systemd/system/provaneo-ship.service
[Unit]
Description=Ship Provaneo receipts
After=network-online.target

[Service]
ExecStart=/usr/local/bin/provaneo-recorder ship --config /etc/provaneo/recorder.toml --follow
Restart=always
RestartSec=5
# The spool and the key are all it touches.
ProtectSystem=strict
ReadWritePaths=/var/lib/provaneo
PrivateTmp=true
NoNewPrivileges=true
User=provaneo

[Install]
WantedBy=multi-user.target
```

On Windows, run the same command through the task scheduler at startup, or any service
wrapper you already use. There is no installer and no service of our own, deliberately:
one binary and a configuration file is less to trust.

## What it needs

A few megabytes of memory. At a thousand actions a minute the recorder settles at about
11 MB resident and the shipper peaks around 13 MB, and the queue between the hot path and
the writer is bounded, so a burst cannot be absorbed as memory without limit.

Disk is the one thing to size. A receipt is about 1.5 KB, so a thousand actions a minute
is roughly 2 MB an hour. Set `spool.max_bytes` to what you can spare and state what
happens when it fills.
