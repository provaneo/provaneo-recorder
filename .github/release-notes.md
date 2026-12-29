<!-- The release body. GitHub keeps the line breaks in a release body, unlike a README, so
     a paragraph wrapped at 90 columns renders as a narrow column with half the page empty.
     EVERY PARAGRAPH AND BULLET IS ONE LINE HERE ON PURPOSE. .github/notes-check.py refuses
     to publish if that stops being true. Code blocks are left alone, since their breaks are
     the commands. -->

Connect it to your agent. It writes a signed receipt for each tool call that goes through it. Anyone can check that receipt offline, with no account.

Download the archive for your machine and unpack it. The program is one file, with the documentation and a few examples beside it. Then three commands:

```
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username
provaneo-recorder tap --config recorder.toml -- <the command your agent already uses>
provaneo-recorder verify
```

Or `provaneo-recorder read` in place of the last one, for the same receipt in sentences.

`init` sets the folder up and asks for the two choices that have no default anywhere in this product. `tap` starts your tool server itself and passes every message through unchanged, so your application does not change. `verify` is built from the published reader, so the answer you get is the answer anybody else gets; this release was built against the reader's v0.1.16. The README walks the whole thing with real output.

## The files in this release

<!-- files: this list is checked against the files actually published, and the release
     fails if the two differ. Keep one file a line and nothing else inside the markers. -->
<!-- files:begin -->
- `provaneo-recorder-<version>-linux-x86_64.tar.gz`
- `provaneo-recorder-<version>-linux-arm64.tar.gz`
- `provaneo-recorder-<version>-windows-x86_64.zip`
- `provaneo-recorder-<version>-windows-arm64.zip`
- `SHA256SUMS`
- `SHA256SUMS.sigstore.json`
- `provaneo-recorder-<version>-sbom.cdx.json`
<!-- files:end -->

There is no Mac archive in this release. On a Mac, build from source, which is one command.

## What is new in 0.1.16

**A receipt that nothing attributes to anybody now fails rather than being reported as unsigned.** `verify` and `read` are built from the published reader, and its v0.1.15 changed two verdicts: a receipt carrying no signature, and a receipt that claims a sequence number without a prev_hash or the other way round, are now failures rather than notes. Both exit 1. If a script of yours treated exit 0 as "this record is sound", it was being told that about records whose author had never been checked, and it now reads 1 instead. Nothing about a sound receipt changed: the same receipt that passed before passes now, with the same output.

The documents also carry corrected cost figures. What the recorder adds to a call was measured by timing the whole round trip through it and labelling that as the added cost, which overstated it about threefold; every table in `docs/load.md` and `docs/gateway.md` is re-measured with the traffic run twice, straight and recorded, and now says on which day, against which version and on which machine it was taken.

## What is new in 0.1.15

**The program is the same as 0.1.13, and so was 0.1.14.** What changed in 0.1.14 was that the npm packages are built and published by the release itself rather than by hand, so that each npm version carries provenance saying which commit and which workflow run produced it. That job did not run: it updates npm before publishing, asked for the newest one, and the newest npm had moved to a version requiring a newer Node than the release pins, so it refused to install and the job stopped before it had downloaded anything. Both versions are pinned now. There is no 0.1.14 on npm, and there will not be: a tag runs the workflow as it stood at that tag, so the fix can only arrive with a new one. If you install from the archive on this page rather than from npm, 0.1.13, 0.1.14 and 0.1.15 are the same program.

## Earlier releases

Every earlier version has its own page, with what changed in it: <https://github.com/provaneo/provaneo-recorder/releases>. These notes used to repeat all of them, which made the newest change the hardest thing on the page to find.

Two of those pages are worth knowing about. 0.1.10 carries the receipt for a call too large to read, the rules example with all five kinds of entity, and the sending token that expires. Nothing was ever published under 0.1.9: its build failed before the publishing step, so no file, checksum or signature has ever existed for it, and its tag is left where it is rather than moved onto working code.
