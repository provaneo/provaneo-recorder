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

`init` sets the folder up and asks for the two choices that have no default anywhere in this product. `tap` starts your tool server itself and passes every message through unchanged, so your application does not change. `verify` is built from the published reader, so the answer you get is the answer anybody else gets; this release was built against the reader's v0.1.14. The README walks the whole thing with real output.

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

## What is new in 0.1.14

**The program is the same as 0.1.13.** Nothing in it changed, and a release that says otherwise to look busier would be an odd thing to find in a product about records you can check. What changed is where the npm packages come from: they are now built and published by this release itself, from these archives, instead of by hand on a laptop. Each npm version therefore carries provenance, which says which commit and which workflow run produced it and can be checked with `npm audit signatures`. If you install from the archive on this page, nothing about this release differs from the last one.

## What is new in 0.1.13

**The read-out no longer denies the one thing a receipt can hold.** A receipt carries the names of a call's arguments and a fingerprint of them, and the recorder puts no value in a receipt on its own. You can ask it for one: a selector can keep the first characters of an argument, or keep it whole when it matches a list you gave, and both are in the configuration file because the disclosure is yours to choose. `read` ignored its own exception. With a selector declared on a file path it printed that it could not tell you which file, and then printed the start of the path four lines further down. The sentence now depends on whether there is a declared fact to name: with none it says the recorder puts no value in a receipt on its own, and with one it names the exception and points at the paragraph describing it. The paragraph about the declared facts also no longer says they were worked out rather than copied, because two of the four forms copy part of the value by design.

**The front pages explain what they are talking about.** The README, the install guide and the page on npm opened by asking for an agent that calls tools over a protocol, which is a sentence that only makes sense to somebody who already knows the answer. They now say what an agent is, what a tool call is, what this program does between the two, and what a receipt is, before anything technical. You also no longer need an agent of your own to try it: the download and the npm package both carry a small tool server, and the quickstart points at it.

**The two ways to install it are described together.** The archive from this page and the npm package are the same program, and each page described only its own route as though the other did not exist.

## Earlier releases

Every earlier version has its own page, with what changed in it: <https://github.com/provaneo/provaneo-recorder/releases>. These notes used to repeat all of them, which made the newest change the hardest thing on the page to find.

Two of those pages are worth knowing about. 0.1.10 carries the receipt for a call too large to read, the rules example with all five kinds of entity, and the sending token that expires. Nothing was ever published under 0.1.9: its build failed before the publishing step, so no file, checksum or signature has ever existed for it, and its tag is left where it is rather than moved onto working code.
