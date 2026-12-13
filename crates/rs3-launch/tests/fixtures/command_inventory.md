# Team commands of the stock game and the supported mods

Read by `cascade_inventory.rs`: each command's id, its name and where our menus put it.

| Id | Command | Mapping |
|---|---|---|
| V1 | Go-Code Alpha (J) | `RB` |
| V2 | Go-Code Bravo (K) | `RB` |
| V3 | Go-Code Charlie (L) | `RB` |
| V4 | Go-Code Zulu (Comma) | `RB`, KEY |
| V5 | Toggle Team Hold (R) | `RB` |
| V6 | Toggle All Team Hold (H) | `RB`, GAP |
| V7 | Team Regroup (`RegroupOnMe`; no default key; Action tap on the floor in reach) | `LB`, `RB` |
| V8 | Rules of Engagement (F) | `RB` |
| V9 | Toggle Sniper Control (T) | KEY, GAP |
| V10 | Teams Status (8) | KEY, GAP |
| V11 | Next Waypoint (`SkipDestination`, N) | KEY, GAP |
| V12 | Next Team (PageUp) | `RB` |
| V13 | Previous Team (PageDown) | `RB` |
| V14 | Operative Menu (`OperativeSelector`, 7, held) | KEY |
| V15 | Next Member (End) | KEY |
| V16 | Previous Member (Home) | KEY |
| V17 | (team speed: `TeamMovementMode`, an exec with **no key, no Options entry and no localized name**) | GAP |
| V18 | Toggle Map (G) | KEY |
| V19 | Action tap at a target out of reach | `LB`, KEY |
| V20 | Order on Zulu (right click on a rose entry) | - |
| V21 | Team Move To | `LB` |
| V22 | Move & Grenade > Frag / Gas / Flash / Smoke Grenade | `LB` |
| V23 | Open | `LB` |
| V24 | Open & Clear | `LB` |
| V25 | Open & Grenade > (Frag/Gas/Flash/Smoke) | `LB` |
| V26 | Open, Grenade & Clear > (Frag/Gas/Flash/Smoke) | `LB` |
| V27 | (locked door: no extra entry) | - |
| V28 | Close | `LB` |
| V29 | Clear | `LB` |
| V30 | Grenade > (types) | `LB` |
| V31 | Grenade & Clear > (types) | `LB` |
| V32 | Open / Close (window-door) | `LB` |
| V33 | Climb | `LB` |
| V34 | Come With Me | `LB` |
| V35 | Stay Here | `LB` |
| V36 | Secure | `LB` |
| V37 | Computer / KeyPad / Plant Device | `LB` |
| V38 | Disarm System | - |
| V39 | Disarm Bomb | `LB` |
| V40 | Arm Bomb | `LB` |
| T1 | Action_EX | `LB` |
| T2 | MoveOut_EX | `LB` |
| T3 | Hold_EX | `RB`, KEY |
| T4 | SelectTeam_EX n (0 clears; 1, 2, 3 select a whole AI team, which then follows its plan) | `RB` |
| T5 | Cover_EX | `LB` |
| T6 | SnipersFree_EX | GAP |
| T7 | SnipersTag_EX | `LB` |
| T8 | NextMember_EX / PreviousMember_EX | KEY |
| T9 | NextTeam_EX / PreviousTeam_EX | `RB` |
| T10 | NoHUD_EX | KEY |
| T11 | Debug_EX | n/a |
| E1 | Fast Team Move To (Run held when the order is given) | `LB` |
| E2 | ToggleRadioSilence | `RB`, KEY, GAP |
| E3 | RulesOfEngagement (override) | - |
| S1 | AutoCornerCam | KEY |
| S2 | (snake cam at a door) | n/a |
| S3 | Customize / Window | n/a |
| S4 | HuntMe, MoreTangos, WhiteOut, hip-position debug | n/a |
| P1 | Recover fallen contractor kit | - |
| D1 | Cut door tripwire | `LB` |
| D2 | Defuse door trap | - |
| D3 | Plant wall charge | `LB` |
| D4 | Collect intel | `LB` |
| D5 | Restrain civilian | `LB` |
| D6 | Assist downed operator | `LB` |
| D7 | Compliance (yell) | GAP |
| W1 | Disarm Bomb, the wire panel | - |
| W2 | Cut wire 1-5 | GAP |
| W3 | Withdraw | GAP |
| I1 | ToggleTeamHold / ToggleAllTeamsHold (override) | - |
| I2 | Floor query | - |
| I3 | Laptop, floppy, oxygen provider, enemy-Rainbow interactions | n/a |
| X1 | AthenaSword / Iron Wrath `M_AIMod` (`R6RainbowAI_X`) | n/a |
| X2 | Terrorism (game type) | KEY |
| X3 | Zombie Expedition | KEY |
| X4 | Intel Task | - |
| X5 | R6InputModes, R6ModernHandling | n/a |
| X6 | OpenRVS, Merc2 (`RPGController`, `RolePlayerPawn`), RandomOps | n/a |
| O1 | Stack Up | `LB` |
| O2 | Stack & Check | `LB` |
| O3 | Peek | `LB` |
| O4 | Peek & Clear | `LB` |
| O5 | Ease Open | `LB` |
| O6 | On My Grenade | `LB` |
| O7 | The 6 breach orders (Breach Charge & Clear; Breach Charge, Flash & Clear; Breach Charge, Gas & Clear; Breach Charge; Shotgun & Clear; Shotgun, Flash & Clear) | `LB` |
| O8 | Cover Here (id 240) | `LB` |
| O9 | ROE: <mode> (id 242), SmartRoe key | `RB`, KEY |
| O10 | Team Hold, All Teams Hold, Fall In | `RB` |
| O11 | Clear Selection | - |
| O12 | Next Team (held, `NextTeam_EX`) | `RB` |
| O13 | Go Alpha / Bravo / Charlie / Zulu | `RB` |
| O14 | Search, Search Carefully, Stop Search | `LB`, `RB` |
| O15 | Select Green / Red / Gold | `RB` |
| O16 | Snipers Free | - |
| O17 | Group toggle (LB tap on a Rainbow), group move | `LB` |
| O18 | Tag for snipers (LB tap on a live terrorist) | `LB` |
| O19 | Player door rose: Open / Ease Open / Close / Ease Close | - |
| O20 | Fast (Run held) | - |
