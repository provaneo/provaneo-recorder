# The npm packages

`npm install -g provaneo-recorder` installs the same binary the releases page offers. This
folder is what builds and checks the packages that make that work. It holds no binary: a
release's own archives are the input.

## What gets published

Five packages, all at the release's version.

| Package | What is in it |
| --- | --- |
| `provaneo-recorder` | The command, a small Node wrapper, plus `docs/` and `examples/` |
| `@provaneo/recorder-linux-x64` | One prebuilt binary |
| `@provaneo/recorder-linux-arm64` | One prebuilt binary |
| `@provaneo/recorder-win32-x64` | One prebuilt binary |
| `@provaneo/recorder-win32-arm64` | One prebuilt binary |

The four binary packages carry `os` and `cpu`, and the first declares them as optional
dependencies, so a package manager installs exactly the one that matches the machine.
Somebody installing downloads 6 MB, not 24 MB, and never receives a binary they cannot run.

The package people install is unscoped on purpose. `npx` looks for a command whose name
matches the package's, so `npx provaneo-recorder` works where `npx @provaneo/recorder`
would not.

## No install script, and that is not a style choice

npm 12 does not run `preinstall`, `install` or `postinstall` by default, and resolves
neither git dependencies nor remote tarballs. The usual way to put a binary on npm, a
`postinstall` that downloads it, now installs a package that reports success and then does
not work. Nothing here runs at install time and nothing is downloaded: the binary is
already inside the tarball npm fetched, covered by npm's own integrity check.

## Building

```
./build.sh <version> <directory of unpacked release archives> <output directory>
./test.sh <output directory>
```

`build.sh` expects the archives unpacked exactly as they come off the releases page, as
`<dir>/provaneo-recorder-v<version>-<archive name>/`. It copies each binary into its
package, records its SHA-256 in that package's README, and fills the same digests into the
README of the package people install, so every digest published is taken from the file
actually shipped rather than typed.

`test.sh` packs the packages, installs the pair for the current machine into an empty
project, and runs the quickstart through the installed command: `init`, a real MCP session
through the tap, `verify` and `read`. It also checks each packaged binary against the
digest its README states, and that a machine with no build is told so rather than left with
a command that fails obscurely. It needs no registry.

## Publishing

**Build from a published release, never from the working tree.** The npm packages carry
binaries, and the only binaries anyone can check are the ones on a release page.

```
npm publish <each binary package>.tgz --access public
npm publish provaneo-recorder-<version>.tgz
```

The binary packages go first: the last one names them, so they have to exist.

Two things that cost an hour the first time:

1. **A new package name is staged, not published.** npm puts a placeholder version
   `0.0.0-stage` on the name and waits for a maintainer to approve the real version, with
   two-factor, on npm's Staged Packages page. Until then the name exists and the release
   does not, which reads from outside exactly like a finished publish.
2. **npm serves a new package slowly and unevenly.** For a few minutes the full package
   document answers 404 to anyone not signed in while the version document and the tarball
   answer 200. npm skips an optional dependency it cannot see, so `npm install` reports
   success, installs no binary, and the command then refuses. Check that all four binary
   packages answer, then install from the public registry with an empty cache and run the
   quickstart, before saying a release is out. A registry mid-publish and a private package
   look identical from outside.

## Still to do

Publishing by hand needs a token or a sign-in on somebody's machine. npm's trusted
publishing removes both: a workflow publishes with provenance and no token exists anywhere.
It cannot be set up before a package's first publish, because the setting lives on the
package's own page, and each of the five takes its own configuration. The release workflow
can build and publish these packages once that is in place.
