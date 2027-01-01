# Security policy

## Reporting a problem

Please report security problems privately, through GitHub's private vulnerability reporting: open the repository's **Security** tab and choose **Report a vulnerability**. Do not open a public issue for them.

Say what the problem is, how to reproduce it, and what it could let someone do. We will answer in the report.

## What counts

- Anything in Open-R63's own code that a crafted file (a map, a mod package, a planning file, a saved game, a settings file) could use to run code, read or write files outside the game's folders, or crash the host in a way that is not a plain refusal.
- Anything that could make the launcher install or start something that is not a release of this project, or that breaks its folder during an update.
- Anything in the build or CI setup that could leak secrets or let an outside change run with write access.

The original game's own bugs, and mods that behave badly in the original game too, are normal issues, not security problems. Online play is not built yet, so it has no network attack surface today.

## Supported versions

The newest release on the [Releases page](https://github.com/PeterRichardsonGolf/open-r63/releases) and the latest `main` are supported. All releases so far are pre-releases. A fix comes as a new release with a higher number, and older releases do not get one of their own.

A release that has a security problem is taken off the list, so the launcher does not offer it any more, and is replaced by a higher number. If you have it, go back to the version before on the launcher's News page, or install the newer one.

Each release has a file `SHA256SUMS` with the checksums of its downloads. Releases that the launcher can install are also signed (`updates.json` and `updates.json.sig`), and the launcher refuses one whose signature is not this project's. The programs themselves are not signed yet, so Windows can warn about them.
