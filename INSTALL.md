# Installing the recorder

Three ways in, in the order most people want them. Whichever you choose, the recorder
will refuse to start until you have stated two things: what happens when policy cannot be
evaluated, and which receipts are lost if the spool fills. Both are in `recorder.toml` and
neither has a default.

## 1. A release archive

Download the archive for your machine from the releases page, unpack it, and run the
binary. It needs nothing installed.

```
tar -xzf provaneo-recorder-v0.1.0-linux-x86_64.tar.gz
cd provaneo-recorder-v0.1.0-linux-x86_64
./provaneo-recorder --version
```

On Windows, unzip and run `provaneo-recorder.exe` from a terminal. It is not code signed,
so double-clicking it shows an unknown publisher warning; running it from a terminal does
not.

Check what you downloaded before you run it:

```
sha256sum -c SHA256SUMS
```

The checksums file is signed by the release workflow through its own identity, and the
signature sits beside it on the release page as `SHA256SUMS.sigstore.json`. To check it you
need [cosign](https://docs.sigstore.dev/) or the sigstore CLI. Note what that signature
covers: the list of checksums, not each archive directly, so it tells you the list came
from our release workflow and `sha256sum -c` ties your download to that list.

## 2. From source

Needed on macOS, which has no release archive today, and fine anywhere else. It takes a
Rust toolchain and about two minutes.

The record's shape lives in its own repository and is a path dependency, so clone both
side by side:

```
git clone https://github.com/provaneo/provaneo-receipt
git clone https://github.com/provaneo/provaneo-recorder
cd provaneo-recorder
cargo build --release
./target/release/provaneo-recorder --version
```

## 3. A container image

An image is built for each release at `ghcr.io/provaneo/provaneo-recorder`, but it is not
usable yet: the package is not readable without a GitHub login, and we have not run it
ourselves. Use the archive or build from source until this paragraph says otherwise.

When it is published, this is the shape of it:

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
