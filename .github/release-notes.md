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

`init` sets the folder up and asks for the two choices that have no default anywhere in this product. `tap` starts your tool server itself and passes every message through unchanged, so your application does not change. `verify` is built from the published reader, so the answer you get is the answer anybody else gets; this release was built against the reader's v0.1.17. The README walks the whole thing with real output.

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

There is no Mac archive in this release. On a Mac, build from source: two clones and a build, because the record format is a path dependency on a sibling checkout.

## What is new in 0.1.18

**Nothing was published as 0.1.17.** That release was built and its Windows halves failed, so the run stopped before it wrote anything: there is no 0.1.17 download, no 0.1.17 package, and the tag is left where it is rather than moved onto working code, because a tag that names bytes nobody can download is a fact about what happened. The cause was this repository's own notices script reading `cargo metadata` with the platform's default code page instead of UTF-8, which only ever went wrong on Windows and had never run there: it was checked on Linux alone. It now runs on Windows on every change, and was watched failing on the old script before it was relied on. Everything 0.1.17 was going to carry is in this release.

**`verify` and `read` are built from the checker released today.** This download's reader moves from 0.1.16 to 0.1.17, and that is not housekeeping: until 0.1.17 the checker could not read `receipts.jsonl`, the file this recorder writes, and pointing it at one answered `not valid JSON: trailing characters at line 2 column 1`. A file holding one receipt now reads either way round, and a file holding several is refused with the two commands that do work rather than with a parse error. The checker shipped as a separate download on the same day carries the same change, so the answer you get from this binary and the answer a stranger gets from theirs are still the same answer.


**You no longer need an agent of your own to get to a real receipt.** The quickstart has always offered a tool server in the download, `examples/mcp-echo-server.mjs`, but a server answers nobody until a client speaks to it, so pointing the recorder at it wrote the configuration receipt and nothing else. The client that drives it is in the same folder and is now named in the steps: `node examples/session.mjs provaneo-recorder recorder.toml`. That runs one short session through the recorder in front of the echo server, initialise, list the tools, then three calls of which the tool refuses one and one names a tool that does not exist, and writes a receipt for each. `verify` and `read` then have something to read back. It also finds the echo server beside itself rather than in the directory you are standing in, so it runs from anywhere, which is what an installed package needs.

**A tap whose tool server exits without saying anything now says so.** It waited, printing nothing, which is what a mistyped server command looked like: the recorder was waiting on a client that had no reason to speak again. It now ends the run and names the command it started, so you can see which half is wrong. Tapping a command that exits at once is still a normal thing to do, to write a configuration receipt and nothing else, so this is a warning beneath the summary and not a failure.

**The connector pages now match what the program reads.** The Slack setup page named a settings file nothing reads, in a shape nothing parses, so every live step printed that it was skipped, which reads like a test that found nothing rather than one that never ran; it now uses the file `PROVANEO_SWITCH_SETTINGS` names, with the keys the code really takes. The GitHub page's copy command named a path that is not in this repository. Both pages, and the Okta and AWS ones, keep credentials outside the working tree, and the ignore rules cover them anyway for anyone who puts them somewhere else.

**On a Mac, build from source.** This download has carried no Mac archive for several releases, and the package refuses to run on a Mac and says why. The pages used to offer the last release that did carry Mac archives as the other route; they no longer do, because it is many releases back and predates behaviour every page here describes in the present tense, so a reader sent there got a program that disagreed with the instructions beside it. Both now send you to the build, which works on either chip, and say that it is two clones and a build rather than one command.

**This download carries no part of the off switch.** Withdrawing an agent's access across connected systems is a separate command, and the gateway's own switch interface is a set of flags on `gateway`; both live in the repository behind a build feature which is off by default, so no archive and no package on this page contains either, and building one that does is a deliberate act. What the repository holds is the connectors and the executor; the half that compiles a plan and signs it is a service reached over the network, with a token and a trust root that do not come with a download. The release build and the tests now check both halves of this rather than leaving it to be remembered.

## What is new in 0.1.16

**A receipt that nothing attributes to anybody now fails rather than being reported as unsigned.** `verify` and `read` are built from the published reader, and its v0.1.15 changed two verdicts: a receipt carrying no signature, and a receipt that claims a sequence number without a prev_hash or the other way round, are now failures rather than notes. Both exit 1. If a script of yours treated exit 0 as "this record is sound", it was being told that about records whose author had never been checked, and it now reads 1 instead. Nothing about a sound receipt changed: the same receipt that passed before passes now, with the same output.

The documents also carry corrected cost figures. What the recorder adds to a call was measured by timing the whole round trip through it and labelling that as the added cost, which overstated it about threefold; every table in `docs/load.md` and `docs/gateway.md` is re-measured with the traffic run twice, straight and recorded, and now says on which day, against which version and on which machine it was taken.

## What is new in 0.1.15

**The program is the same as 0.1.13, and so was 0.1.14.** What changed in 0.1.14 was that the npm packages are built and published by the release itself rather than by hand, so that each npm version carries provenance saying which commit and which workflow run produced it. That job did not run: it updates npm before publishing, asked for the newest one, and the newest npm had moved to a version requiring a newer Node than the release pins, so it refused to install and the job stopped before it had downloaded anything. Both versions are pinned now. There is no 0.1.14 on npm, and there will not be: a tag runs the workflow as it stood at that tag, so the fix can only arrive with a new one. If you install from the archive on this page rather than from npm, 0.1.13, 0.1.14 and 0.1.15 are the same program.

## Earlier releases

Every earlier version has its own page, with what changed in it: <https://github.com/provaneo/provaneo-recorder/releases>. These notes used to repeat all of them, which made the newest change the hardest thing on the page to find.

Two of those pages are worth knowing about. 0.1.10 carries the receipt for a call too large to read, the rules example with all five kinds of entity, and the sending token that expires. Nothing was ever published under 0.1.9: its build failed before the publishing step, so no file, checksum or signature has ever existed for it, and its tag is left where it is rather than moved onto working code.
