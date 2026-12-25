# Online play: help wanted

Open-R63 plays single player well, but it has no online play yet. The maintainer mostly plays single player and has little networking experience. Work has started on the first step below; the rest is open. If you know networking, Unreal Engine 2 netcode or Raven Shield servers, this is the place where you can help most.

Please read [CONTRIBUTING.md](../CONTRIBUTING.md) first, then say hello in the **Online play** section of GitHub Discussions.

## What exists today

- **Networking is stubbed on purpose.** The game's Winsock imports (`ws2_32.dll` and `wsock32.dll`) are served by `crates/win-api/src/winsock.rs`. Startup, cleanup, byte order and error codes work. `socket` and `WSASocketA/W` fail with `WSAENETDOWN`, so the game carries on offline: the multiplayer menu opens with no servers. Every other socket call answers "not a socket". `gethostbyname` resolves nothing.
- **The importer leaves networking files out.** `rs3 mods import` does not copy a changed `R6GameService.dll` (such as the community's patched one) or the Community Edition pack's `wsock32.dll` proxy. Which `R6GameService.dll` to use is decided together with online play.
- **The roadmap's "Online (R6)" items** ([`docs/roadmap.md`](roadmap.md)), with sizes (S under a day, M a few days, L one to two weeks, XL several weeks):
  - sockets over `std::net` (L);
  - the `R6GameService` and patched-DLL decision, the server list, and join by IP (L-XL);
  - a dedicated server (L);
  - interop with the original game and community servers (M).
- **The planned M6 network test kit** (not started; it gets its own spec first): fake links, bad-connection links and a lab table, so network code can be tested without the internet.

## The reference to follow

[OpenRVS](https://github.com/OpenRVS-devs/OpenRVS) (GPL-3) keeps online play alive for the original game. Its server list and beacon are the design to follow, and its community servers are the ones we want to talk to. Reimplement its behaviour; don't copy its code. The community's server registry and guides by [willroberts](https://github.com/willroberts) (raven-shield-2020, openrvs-registry) are useful too.

## The plan

The original networking and OpenRVS come first, so that players can meet people on the original game. A new system of our own could come later; tell us in Discussions whether you would want one.

1. **Sockets over `std::net`.** Replace the stubs with real UDP and TCP sockets, with the same Winsock behaviour the game expects (blocking modes, `select`, error codes).
2. **Join by IP** against an original 1.60 server, for example the original game run as a server under Wine or Proton.
3. **The server list**, following the OpenRVS design.
4. **A dedicated server** run by Open-R63.
5. **Talking to community servers** that run the original game with OpenRVS.

Each step is useful on its own, and each can be a separate pull request. Say hello in Discussions before you start one, so that two people don't build the same thing.

## How to test

- Network tests use fake links: loopback or in-memory transports. A test must never need the internet, so it runs the same in CI and offline.
- Game tests need your own install of *Rainbow Six 3 Gold* 1.60 (build 412). Set `RS3_GAME_DIR`, or skip them with `RS3_SKIP_GAME_TESTS=1` (see [CONTRIBUTING.md](../CONTRIBUTING.md)).
- Every run writes its log under `~/.local/share/rs3/sessions/<id>/`; `docs/devenv.md` explains the files.

## Where to talk

The **Online play** section in GitHub Discussions. Issues for this work carry the `online` and `help wanted` labels.
