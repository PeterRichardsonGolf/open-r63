# Security policy

## Reporting a problem

Please report security problems privately, through GitHub's private vulnerability reporting: open the repository's **Security** tab and choose **Report a vulnerability**. Do not open a public issue for them.

Say what the problem is, how to reproduce it, and what it could let someone do. We will answer in the report.

## What counts

- Anything in Open-R63's own code that a crafted file (a map, a mod package, a planning file, a saved game, a settings file) could use to run code, read or write files outside the game's folders, or crash the host in a way that is not a plain refusal.
- Anything in the build or CI setup that could leak secrets or let an outside change run with write access.

The original game's own bugs, and mods that behave badly in the original game too, are normal issues, not security problems. Online play is not built yet, so it has no network attack surface today.

## Supported versions

Only the latest `main` is supported. There are no binary releases yet.
