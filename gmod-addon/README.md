# Funk System

- Aufgeteilt in mehrere Kanäle
- Mit einem Funkrucksack oder einem Speziellen Comlink kann man den Langstrecken Funk aktivieren
- lokal hören (wenn man vor dem Spieler steht) togglebar mit Knopfdruck
- Langstreckenfunk Cross Server Voice
- Kurzstreckenfunk Kein Cross Server Voice
- Funktionalität für Eventteam:
  - Funk mit EMP oder Störsender für eine ganze Map Stören oder Funk Frequenzbereiche Stören
    - Funkfrequenzen 100 - 65535 sind störbar (Alle anderen nicht)
- Funk Keybinds (USER kann sie frei einstellen):
  - KEY_M Langstreckenfunk
  - KEY_X Kurzstreckenfunk
  - Taste(n) zum Kurzstreckenfunkkanal Wechseln
  - Taste(n) zum KurzstreckenfunkUI Öffnen
  - Taste(n) zum Kurzstreckenfunkkanal Stumm Schalten
  - Taste(n) zum Langstreckenfunkkanal Wechseln
  - Taste(n) zum LangstreckenfunkUI Öffnen
  - Taste(n) zum Langstreckenfunkkanal Stumm Schalten
- Kurzstreckenfunk:
  - 1 Funkkanal Aktiv, 5 Kanäle passiv (Davon ist 1 Kanal der Squadfunk)
- Langstreckenfunk:
  - 1 Funkkanal Aktiv andere sind in der UI daraufhin wählbar
- Wenn man Temporär in ein Squad zugeteilt wird joined man direkt in den Squadfunk und verlässt den alten
- Wenn man in keinem Squad ist / neu auf dem Server ist hat man keinen Squadfunk
- Teammitglieder Channels:
  - Cross Server Voice
  - Teammitglieder oberfläche in GAS oder SAM um anderen Teammitgliedern auf deren Servern beizutreten
  - Teammitglieder werden nicht gehört von Usern

## Kanal Aufteilung

- Kanal 0
  - Broadcast Kanal, wird von jedem gehört
  - OOC & IC
- Kanal 1 - 30
  - Reservierte Kanäle für Team mitglieder & Administrativen Sachen
  - OOC
  - Aufteilung
    - Kanal 1: Alle TMS
    - Kanal 2: Alle Admins
    - Kanal 3: Alle Moderatoren
    - Kanal 4: Alle Supporter
    - Kanal 5: Alle Entwickler
    - Rest frei nutzbar
- Kanal 30 - 300
  - Ticket System?
- Kanal 301 - 500
  - Basis Kanäle für die aktuelle Map
  - Synchronisiert um Maps von der Navy Verwaltung zu verbinden?
- Kanal 501 - 600
  - Kanal 501 = SOS / ROT-NULL
  - Medizinische Nothilfe
  - Definiert und Synchronisiert
  - sind nur Global wenn man mit einem Funkrucksack funkt
- Kanal 601 - 700
  - Technische Nothilfe
  - Definiert und Synchronisiert
  - sind nur Global wenn man mit einem Funkrucksack funkt
- Kanal 700 - 999
  - Fahrzeug Kanäle
  - Raumschiff / Panzer Kanäle
- Kanal 1000 - 10000
  - Squad Kanäle, pro Squad wird einer zugewiesen
  - Werden nicht Synchronisiert
  - Müssen definiert werden beim Squadbeitritt auf den Server
- Kanal 10000 - 20000
  - Langstrecken Funkkanäle
  - Sind Global und müssen über die Server Synchronisiert werden
- Kanal 20000 - 65535
  - öffentliche Frequenzen?
  - werden nicht Synchronisiert
  - sind nur Global wenn man mit einem Funkrucksack funkt

## Implementation Plan

### Architecture Overview

The addon is split across server (`sv_*`), client (`cl_*`), and shared (`sh_*`) files, already wired together in `sv_comlink.lua` / `cl_comlink.lua`. The binary module `sebrp_funk` is the bridge to the voice-relay daemon for cross-server voice.

Two distinct radio modes:

- **Short-range (Kurzstreckenfunk)** — local server only, engine voice routing via `PlayerCanHearPlayersVoice`, no daemon involvement
- **Long-range (Langstreckenfunk)** — cross-server, routed through the voice-relay daemon via `sebrp_funk.CrossServerVoice(sid, true, ch_id)`

---

### Step 1 — Channel data model (`sv_channels.lua`)

Replace the current stub with a proper channel registry.

**Channel object** (server-side table):
```lua
{
    id          = <number>,       -- channel ID (0–65535)
    cross_server = <bool>,        -- true = long-range (daemon relay)
    short_range_enabled = <bool>, -- true = local voice routing allowed
    jammable    = <bool>,         -- true if id >= 100 (per spec)
    members     = {},             -- set of SteamID64 strings currently active-transmitting
    listeners   = {},             -- set of SteamID64 strings passively subscribed (short-range only)
}
```

**Channel ranges** (already partially defined, make them proper constants):

```text
0           broadcast — heard by all, OOC+IC, not jammable
1–30        staff/team, OOC, cross-server, not jammable
31–300      ticket system (future)
301–500     base/map channels, cross-server
501–600     emergency (medical), cross-server, backpack required for global
601–700     emergency (technical), cross-server, backpack required for global
701–999     vehicle channels
1000–9999   squad channels, local only, server-assigned per squad
10000–19999 long-range channels, cross-server (daemon-synced)
20000–65535 public open channels, local only unless backpack equipped
```

**Key functions to implement**:

- `SEB_COMLINK.GetOrCreateChannel(id)` — returns existing or creates new channel object
- `SEB_COMLINK.FindChannelByID(id)` — lookup
- `SEB_COMLINK.AssignSquadChannel(squad_id) -> ch_id` — pick next free slot in 1000–9999, remember mapping
- `SEB_COMLINK.ReleaseSquadChannel(squad_id)` — free the slot when squad disbands
- `SEB_COMLINK.IsCrossServer(ch_id)` — returns true for ranges 1–30, 301–600, 10000–19999 (and 0)
- `SEB_COMLINK.IsJammable(ch_id)` — returns ch_id >= 100
- `SEB_COMLINK.CanUseGlobalOnChannel(ply, ch_id)` — requires backpack for 501–700 and 20000–65535

---

### Step 2 — Player state model (server-side, `sv_comlink.lua`)

Each player needs:

```lua
ply.__funk = {
    -- Short-range
    sr_active    = <ch_id or nil>,   -- currently transmitting on
    sr_passive   = { ch_id, ... },   -- up to 5 passive listen channels (incl. squad channel)
    sr_muted     = { [ch_id]=bool }, -- per-channel mute state

    -- Long-range
    lr_active    = <ch_id or nil>,   -- currently transmitting on (daemon-relayed)
    lr_channels  = { ch_id, ... },   -- subscribed long-range channels
    lr_muted     = { [ch_id]=bool },

    -- Equipment
    has_backpack = <bool>,           -- WearComsBackpack() result (checked on equip/unequip)
    squad_channel = <ch_id or nil>,  -- assigned by squad system integration
}
```

**Key server net receivers**:

- `sebrp_funk_sr_transmit` `(bool pressed, ch_id)` — player starts/stops short-range TX on channel
- `sebrp_funk_lr_transmit` `(bool pressed, ch_id)` — player starts/stops long-range TX; calls `sebrp_funk.CrossServerVoice`
- `sebrp_funk_sr_join` `(ch_id)` / `sebrp_funk_sr_leave` `(ch_id)` — add/remove passive listen
- `sebrp_funk_lr_join` `(ch_id)` / `sebrp_funk_lr_leave` `(ch_id)`
- `sebrp_funk_sr_mute` `(ch_id, bool)` / `sebrp_funk_lr_mute` `(ch_id, bool)`

**Squad integration hook** (to be called by external squad system):

```lua
SEB_COMLINK.OnPlayerJoinSquad(ply, squad_id)   -- assigns squad channel, joins it
SEB_COMLINK.OnPlayerLeaveSquad(ply, squad_id)  -- removes squad channel, leaves it
```

---

### Step 3 — Voice routing (`sv_routing.lua`)

Replace the current stub with full logic in `PlayerCanHearPlayersVoice`.

Rules (in order):

1. If talker is cross-server speaker (`talker.cross_server_speaker == true`) → `return false` (daemon handles routing, suppress engine)
2. If talker is transmitting short-range (`ply.__funk.sr_active ~= nil`):
   - `ch_id = talker.__funk.sr_active`
   - If channel is jammed (`SEB_COMLINK.IsJammed(ch_id)`) → `return false`
   - If listener has channel in `sr_passive` and has not muted it → `return true, false`
   - Otherwise → `return false`
3. Default → `return nil` (engine default proximity voice)

**Jamming state** (for Event Team feature):

- `SEB_COMLINK.JammedRanges = {}` — list of `{min, max}` ranges currently jammed server-side
- `SEB_COMLINK.SetJammed(min, max, bool)` — add/remove jam range; only affects ch_ids >= 100
- `SEB_COMLINK.IsJammed(ch_id)` — check if ch_id falls within any active jammed range

---

### Step 4 — Equipment check (`sh_bodygroup.lua`)

Implement `WearsHelmet()` and `WearComsBackpack()` using the existing player meta stubs. These should check the player's equipped items/bodygroups. The exact implementation depends on the item system used (likely DarkRP or a custom inventory), but the interface is already defined:

```lua
function PLAYER:WearComsBackpack()
    -- check inventory or entity for backpack item
    -- return bool
end
```

Long-range channels (10000–19999) require either a comlink item or backpack. Emergency channels (501–700) and open channels (20000–65535) require backpack for cross-server routing. Enforce in `SEB_COMLINK.CanUseGlobalOnChannel`.

---

### Step 5 — Client keybinds (`cl_keybinds.lua`)

Extend the current PTT hook to handle both modes and be user-configurable.

**Keybinds needed** (all user-configurable via `CreateClientConVar`):

```text
sebrp_funk_key_lr_ptt      = KEY_M   (long-range PTT)
sebrp_funk_key_sr_ptt      = KEY_X   (short-range PTT)
sebrp_funk_key_lr_next     = (none)  (cycle long-range active channel up)
sebrp_funk_key_sr_next     = (none)  (cycle short-range active channel up)
sebrp_funk_key_lr_ui       = (none)  (open long-range channel UI)
sebrp_funk_key_sr_ui       = (none)  (open short-range channel UI)
sebrp_funk_key_lr_mute     = (none)  (toggle mute on current long-range channel)
sebrp_funk_key_sr_mute     = (none)  (toggle mute on current short-range channel)
```

Use a single `Think` hook that checks all binds and sends the appropriate net messages when state changes.

---

### Step 6 — Client UI (`cl_menu.lua`, `cl_voice_panel.lua`)

Two separate UIs:

**Short-range UI** (`cl_menu.lua`):

- Shows active TX channel + up to 5 passive channels (including squad channel)
- Each row: channel number, mute toggle, leave button
- Join new channel by entering number
- Squad channel row read-only (assigned by server)

**Long-range UI** (`cl_menu.lua`):

- Shows current active TX channel
- List of all subscribed long-range channels (10000–19999) with mute toggle
- Join by entering channel number (only if player has backpack/comlink)
- Channel switch sets new active TX channel

**Voice activity panel** (`cl_voice_panel.lua`):

- Small HUD element showing currently active talkers on your channels
- One row per active talker: player name, channel number, short/long indicator
- Update via net message `sebrp_funk_voice_activity` `(list of {name, ch_id, is_lr})`

---

### Step 7 — Cross-server net message (`sv_routing.lua` + `sv_cross_server_module.lua`)

Fix the existing `sv_routing.lua` stub — `ch_id` is referenced but never read from the net message:

```lua
net.Receive("sebrp_funk_lr_transmit", function(len, ply)
    local pressed = net.ReadBool()
    local ch_id   = net.ReadUInt(16)   -- ← missing in current stub
    ...
end)
```

For long-range TX:

- On press: call `sebrp_funk.CrossServerVoice(sid, true, ch_id)` — daemon routes to all servers with players on that channel
- On release: call `sebrp_funk.CrossServerVoice(sid, false)`
- Server must track which players are on which long-range channels so it can play incoming cross-server voice only to the right listeners

---

### File Summary

| File | Role | Status |
| --- | --- | --- |
| `sv_channels.lua` | Channel registry, range helpers, squad channel assignment, jam state | Stub → needs full impl |
| `sv_comlink.lua` | Entry point, includes, net string registration | Mostly done |
| `sv_routing.lua` | `PlayerCanHearPlayersVoice`, net receivers for TX/join/leave/mute | Stub → needs full impl |
| `sv_cross_server_module.lua` | Daemon connect, long-range TX routing | Mostly done, fix missing `ch_id` read |
| `sh_bodygroup.lua` | `WearsHelmet`, `WearComsBackpack` player meta | Stub → depends on item system |
| `cl_keybinds.lua` | PTT + all configurable keybinds | Partial → extend for SR + all binds |
| `cl_menu.lua` | SR + LR channel UI | Empty → new |
| `cl_voice_panel.lua` | HUD voice activity panel | Empty → new |
| `cl_comlink.lua` | Client entry point | Minimal → extend includes |

---

## Später

- Spieler können mit dem Funkrucksack:
  - Funk Frequenzbereiche auf einer Map stören (Nicht Cross Server)
    - Funkfrequenzen 100 - 65535 sind störbar (Alle anderen nicht)
- Kommandierende Offiziere und Teammitglieder:
  - können in alle Squadfunks
  - können Spieler in Langstreckenfunks zuteilen
- Vielleicht ist die FunkUI später über ein InteraktionsRad (Arma 3 ace Selbstinteraktion) Aufmachbar um Keybinds zu sparen
- Mögliche Funkrelais Entitys?
- Funklautstärke für Langstrecke und Kurzstrecke seperat einstellbar?
- Ticket Channels:
  - Cross Server Voice
  - Teammitglieder oberfläche in GAS oder SAM um anderen Teammitgliedern auf deren Servern beizutreten
  - Teammitglieder und leute im Ticket werden nicht von anderen Usern gehört
