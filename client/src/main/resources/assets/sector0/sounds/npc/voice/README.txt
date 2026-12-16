Sector-0 Infantry NPC Voice Packs
=================================

Drop Vorbis `.ogg` voice lines into the faction bank folders below to enable
unlimited random infantry combat barks with zero code changes:

  npc/voice/ru/     - RU Ratnik / regular military infantry NPCs
  npc/voice/scav/   - Scav / bandit / irregular infantry NPCs
  npc/voice/usa/    - NATO PMC infantry NPCs

Supported file layouts (scanned lazily once at startup):
  1. Flat files:     npc/voice/<bank>/<tag>_*.ogg
                     Example: npc/voice/ru/contact_01.ogg
                              npc/voice/ru/grenade_incoming_01.ogg
  2. Subdirectories: npc/voice/<bank>/<tag>/*.ogg
                     Example: npc/voice/ru/contact/enemy_1.ogg
                              npc/voice/scav/death/die_03.ogg

All 14 combat vocal tags (wire IDs 7..=20):
  7  contact           - Enemy spotted / engaging
  8  reloading         - Reloading weapon under fire
  9  grenade           - Throwing frag grenade (alias: grenade_out)
  10 smoke             - Deploying smoke grenade (alias: smoke_out)
  11 flanking          - Flanking / maneuvering around target
  12 suppressing       - Laying down suppressive fire
  13 man_down          - Squadmate killed nearby
  14 healing           - Applying bandage / tourniquet / painkiller
  15 heard_squad       - Squad member alerting allies to unseen noise
  16 heard_solo        - Solo NPC muttering on unseen noise
  17 grenade_incoming  - Incoming enemy grenade warning
  18 searching         - Investigating last known enemy position
  19 hurt              - Non-lethal hit / wound reaction
  20 death             - Death vocal on kill

Note:
  Infantry NPCs NEVER fall back to armored vehicle `crew/` voice lines.
  When no custom voice pack is installed, speech-only tags stay cleanly silent
  while physical/pain cues use infantry-only non-crew clips.

Importing S.T.A.L.K.E.R. Shadow of Chernobyl voice packs:
  Use your own legitimately owned SoC `gamedata/sounds/characters_voice`
  directory with the included Python 3 importer (stdlib only):

    python tools/import_stalker_voices.py --src "C:\path\to\gamedata\sounds\characters_voice" --dry-run
    python tools/import_stalker_voices.py --src "C:\path\to\gamedata\sounds\characters_voice"

  Optional flags:
    --dst <dir>         Override destination (defaults to this folder)
    --dry-run           Preview planned imports and counts without writing files
    --clean             Remove existing <tag>_*.ogg in destination banks first
    --max-per-tag <N>   Cap variants copied per (bank, tag) (0 = unlimited)
