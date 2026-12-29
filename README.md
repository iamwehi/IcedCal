# IcedCal

A desktop calendar app. `icedcal-core` speaks CalDAV and handles iCalendar data;
`icedcal-app` is the window, built with [iced](https://iced.rs) from the Everforest
Calendar design in `design/`.

```sh
cargo run -p icedcal-app --release            # your calendars
cargo run -p icedcal-app --release -- --demo  # a sample week in memory; nothing is saved
```

On NixOS, enter the development shell first so the libraries iced loads at run time
are on the library path:

```sh
nix develop
cargo run -p icedcal-app --release -- --demo
```

## `crates/icedcal-core`

| Module | What it does |
| --- | --- |
| `ical` | Lossless iCalendar parser/serializer (folding, escaping, RFC 6868 params), typed `IcalTime` (all-day / floating / UTC / TZID), `IcalDuration`, `RecurRule`, TZID resolution (IANA, vendor-prefixed, Windows names), VTIMEZONE generation |
| `model` | `Item` (VEVENT / VTODO) with typed getters/setters that edit the component in place, so attendees, alarms and other clients' X- properties survive; `CalendarObject` = one resource (master + overrides + VTIMEZONEs) |
| `alarm` | `Alarm` (VALARM) with typed trigger (before/after start or end, or a fixed time), action and repeats, edited in place like `Item`; `CalendarObject::alarms_between` lists when alarms go off for every occurrence, overrides included. Events and todos alike; cancelled items and finished todos stay quiet |
| `todo` | Todos: `TodoStatus`; `CalendarObject::current_todo`, the occurrence of a (repeating) todo still to do; `closed_todos`; `set_todo_done`, which ticks off one occurrence of a series (an override with STATUS:COMPLETED, as Thunderbird writes it) or the whole todo |
| `expand` | Recurrence expansion: RRULE (via the `rrule` crate), RDATE, EXDATE, overrides; wall-clock expansion for all-day/floating, zone-aware for TZID series (DST-correct) |
| `edit` | Edit/delete with `EditScope::{ThisOccurrence, ThisAndFollowing, AllOccurrences}`. Pure functions that return what to write back (`EditOutcome`) |
| `caldav` | Async client: discovery (`.well-known`, principal, home set), calendar list / create / rename / delete, time-range queries, multiget, RFC 6578 sync with ETag fallback, conditional PUT/DELETE |

### Typical flow

```rust
let client = CalDavClient::new(Credentials::Basic { username, password })?;
let account = client.discover(&server_url).await?;
let calendars = client.list_calendars(&account.calendar_homes[0]).await?;

// Keep a local copy up to date (store `changes.state` for next time).
let changes = client.sync(&calendars[0], &saved_state).await?;

// Show a week.
let obj = remote.parse()?;
for occ in obj.occurrences(week_start, week_end, user_tz)? {
    let item = &obj.items[occ.item_index];  // summary, location, ...
    // occ.start / occ.end / occ.recurrence_id / occ.is_all_day()
}

// Drag one occurrence to another time, for this and all following occurrences.
let outcome = obj.edit(occ.recurrence_id.as_ref(), EditScope::ThisAndFollowing, user_tz, |it| {
    it.set_start(Some(new_start));
    it.set_end(Some(new_end));
})?;
client.apply_edit(&calendar.href, &remote.href, remote.etag.as_deref(), &outcome).await?;
```

How the edit scopes behave:

- **This occurrence** stores an override (`RECURRENCE-ID`); deleting adds an `EXDATE`.
- **All occurrences** applies content changes to the master and to overrides that had not
  customised that field. Moving the occurrence moves the series by the same amount:
  overrides, EXDATEs, `UNTIL` and `BYDAY`/`BYMONTHDAY` follow, so moving a Monday meeting
  to Tuesday makes it "every Tuesday". If the rule changes, overrides that no longer fall
  on an occurrence are dropped.
- **This and following** splits the series. The original ends just before the occurrence
  (`UNTIL`, or a reduced `COUNT`). A new series with a new UID starts there with the
  change applied, and takes the later overrides with it.

### Tests

```sh
cargo test                     # unit tests + mock-server CalDAV tests
scripts/test-radicale.sh       # end-to-end against a throwaway Radicale (needs uv)
```

The live test can target any server: set `ICEDCAL_TEST_CALDAV_URL`,
`ICEDCAL_TEST_CALDAV_USER` and `ICEDCAL_TEST_CALDAV_PASSWORD`. It creates and deletes
its own calendar.

### Not done yet

- Local persistence is the app's (`icedcal-app`'s `store` keeps `SyncState` and pending
  uploads); the core itself stores nothing.
- Credentials storage (keychain; the app keeps passwords in `config.toml`), OAuth for
  Google, Digest auth.
- Attendees and scheduling (iTIP). Alarm acknowledgement (RFC 9074 `ACKNOWLEDGED`,
  snoozing) is not written.
- `RANGE=THISANDFUTURE` is not emitted; "this and following" always splits the series,
  which every server understands.
- Free/busy and server-side expansion are not used; recurrence is expanded locally.

## `crates/icedcal-app`

The design handoff (`design/`) is implemented as specified: the time grid with both zoom
axes and their anchors, the month grid, the sidebar, the event popover, the editor with
custom recurrence, the "which events?" dialog for repeating events, search, undo, toasts,
the keyboard shortcut sheet and all six themes. Event data goes through `icedcal-core`:
occurrences come from its expansion, and every change is one of its scoped edits.

Beyond the design: a Settings window (toolbar gear, or `,`), custom themes, CalDAV
accounts that sync, a colour of your choice for any calendar, reminders, and tasks.

| Module | What it does |
| --- | --- |
| `app` | State, messages, `update`: navigation, zoom, edits, undo (50 steps), keys |
| `view` | Toolbar, sidebar, popover, search results, dialogs, toast |
| `timegrid`, `monthgrid` | The two grids, drawn on canvases with their own hit testing, drag and resize |
| `editor` | The event and task editor |
| `tasks` | The task list beside the grid |
| `reminders` | Reminders as the editor shows them ("15 minutes before", "the day before at 09:00"), to and from VALARMs; the defaults in `config.toml` |
| `notify` | Which reminders are due, and showing them as system notifications |
| `store` | Calendars, events and tasks on disk, one `.ics` file per event or task; what each account still has to upload |
| `config` | `config.toml`: reading, checking, editing in place; custom theme palettes |
| `settings_ui` | The Settings window: preferences, accounts (checked with the server before saving), and making, renaming and deleting calendars |
| `sync`, `app_sync` | One sync run against a server; when the window starts runs and takes in their results. Also the one-off requests: checking a login, making and deleting a calendar |
| `colors` | Calendar colours: the design's six, or any colour with a fill worked out per theme |
| `rules` | The editor's recurrence model, to and from `RRULE` |
| `layout` | Overlap columns and all-day lanes |
| `paint`, `style`, `widgets`, `theme` | Drawing helpers, widget styles, the shared controls, and the design tokens (`theme.rs` is the handoff's, unchanged) |

### `config.toml`

Preferences you set on purpose live in `config.toml`, in the platform config directory
(`~/Library/Application Support/IcedCal/config.toml` on a Mac, `~/.config/IcedCal` on
Linux; `ICEDCAL_CONFIG` names another file). It is created with comments on first run.
The Settings window edits the same file with `toml_edit`, so comments and hand edits
stay, and the window picks up changes to the file within a second.

```toml
theme = "dusk"          # dark, dark-hard, dark-soft, light, light-hard, light-soft, or your own
week_start = "monday"
clock = "24h"           # or "12h"

[reminders]
notifications = true    # show reminders as notifications while IcedCal runs
timed = "15m"           # added to new events: "none", "0m" (at the start), "10m", "1h", "1d", "1w"
all_day = "none"        # added to new all-day events: "09:00" on the day, "1d 18:00" the day before

[themes.dusk]
name = "Dusk"           # shown in the theme lists
base = "dark"           # start from a built-in theme…
bg0 = "#232a2e"         # …and change any colour token (#rgb, #rrggbb or #rrggbbaa)
green = "#9fc282"

[[accounts]]
name = "Fastmail"
url = "https://caldav.fastmail.com/"
username = "me@fastmail.com"
password = "app-password"   # plain text; the file is written readable by you only
```

A theme can set any token from `theme.rs`, base colours (`bg0`, `fg`, `green`, …) or
roles (`surface`, `primary`, `cal_green_fill`, …). A base colour you change also moves
the roles the base theme draws from it: changing `bg0` changes `surface`, changing
`green` changes the primary button and the green calendar. Mistakes in the file are
listed in Settings and the rest of the file still applies.

### Accounts

Each account is a CalDAV server: its calendars appear in the sidebar under its name and
sync when the window opens, every five minutes, a moment after each change you make,
and on "Sync now" in Settings. Changes are saved here first and uploaded with ETag
checks. If an event changed on the server before your change reached it, the server's
version is kept and a toast says so. Read-only calendars are listed but take no edits.
Removing an account removes its calendars from this computer only; if changes made
here have not reached its server yet, the question says how many will be lost.

Adding an account, or changing its address, username or password, first asks the
server whether they work. The form says what went wrong if they do not (wrong password,
no calendars at that address, server unreachable) and offers "Save anyway", for a
server that is down for now.

An account is identified by its server address and username, so renaming it keeps the
local copy; changing either starts a fresh one.

### Calendars

Settings, Calendars (or the plus beside "Calendars" in the sidebar) makes, renames and
deletes calendars. A new calendar goes on this computer or on an account, and holds
events and tasks, events only, or tasks only (a task list). One on an account is made on
the server at once, with its colour, so the account's other apps get it too; if the
server refuses, the form says why and nothing is made.

A new name for an account's calendar goes up with the next sync, as a colour does, so it
works offline. Deleting asks first and says how many events and tasks go with the
calendar; an account's calendar is deleted on the server too, right away. Read-only
calendars cannot be renamed or deleted. One calendar you can write to always stays.
Calendar changes are not part of undo, and undo does not bring back events of a
deleted calendar.

Calendars can have any colour (Settings, Calendars). The six design colours adapt to the
theme; any other colour gets an event fill mixed for the theme in use. An account
calendar starts with the colour the server gives it, and a colour you pick is sent back
to the server (except for read-only calendars).

### Reminders

Each event has its own reminders, in the editor under Repeat: any number of minutes,
hours, days or weeks before a timed event, or a day and time for an all-day one
("the day before at 09:00"). The popover lists them. They are VALARMs, so they sync and
other apps on your other devices use them too. Reminders other apps wrote that the editor
cannot show (an email, a fixed time, after the end) are listed and kept as they are.
Changing a reminder keeps the rest of its VALARM. For a repeating event, the usual
"which events?" question decides whether one occurrence or the series changes.

New events start with the reminders from `[reminders]` in `config.toml` (Settings,
General): 15 minutes before by default, none for all-day events.

While IcedCal runs, a due reminder shows as a system notification (through
`notify-rust`; on a Mac, IcedCal is not an app bundle yet, so they appear as sent by
Finder). Only calendars shown in the sidebar remind you, and emails are left to
the server. How far reminders have been checked is kept in `reminders.json`. A reminder
that came due while IcedCal was closed shows when it opens, if its event has not ended
(up to a week back). In the demo, reminders show in the window instead.

Tasks have reminders too, counted from when they are due (see Tasks).

### Tasks

The list button in the toolbar (or Shift T) shows the tasks (VTODOs) of the calendars
shown in the sidebar, beside the grid: Overdue, Today, Tomorrow, Upcoming, No due date,
and, on request, Completed. Within a group they go by due time, then priority. The
circle ticks a task off; ticking it again opens it again. Typing in "Add a task" and
pressing Enter adds one with no due date; the plus (or Shift N) opens the editor.

The editor takes a due date, with or without a time, a repeat rule, the list, a priority
(high, medium or low; RFC 5545's 1–4, 5 and 6–9), reminders and notes. A task's reminders
count from its due time (`TRIGGER;RELATED=END`), since most tasks have no start. A
priority or rule from another app the editor cannot show stays as it is. A start time
from another app moves along with the due time.

A repeating task is done one occurrence at a time: ticking it off marks that occurrence
done (an override with STATUS:COMPLETED) and the list moves on to the next one. The list
shows the latest occurrence that has come round if it is still open, else the next one;
older ones left undone are passed over rather than piling up. Edits to a repeating task
ask "which ones?", like events.

On the grids a task sits at the top of the day it is due (or starts, if it has no due
date), above the all-day events. The circle ticks it off, which crosses it out in place;
the title opens it in the editor. A repeating task shows the same occurrences as the
list: the one to do now and those already ticked off. In the time grid a day with more
than six tasks ends in "+n more", which opens the list.

Servers that keep tasks in calendars of their own (task
lists) sync too: such a list shows in the sidebar like any calendar, and the event editor
does not offer it, nor the task editor a calendar that takes only events.

### Data

Data lives in the platform data directory (`~/Library/Application Support/IcedCal` on a
Mac); set `ICEDCAL_DATA_DIR` to use another (`config.toml` then sits there too). The
app keeps its own state there as JSON, not for editing: `settings.json` (days, zoom,
sidebar, view, task list), `calendars.json`, `sync.json` (ETags, sync tokens, uploads still to
do), `reminders.json` (how far reminders have been checked), and
`events/<calendar>/<id>.ics`. On first run there are two empty calendars,
Personal and Work.

Two iced details shaped the drawing code; see the comments in `paint.rs` and `style.rs`:

- A canvas layer draws all its text above all its shapes, and `Frame::with_clip` reorders
  shapes. So only text and icons are clipped, and what must cover text (the selected
  event, a drag) is drawn on a second canvas stacked above the grid.
- A variable font registers at one weight, and cosmic-text prefers any installed font of
  the exact asked weight. The fonts are registered once per weight used so bold text
  stays in Atkinson Hyperlegible.

Debug builds can drive the window and save a screenshot, for checking the UI without
clicking through it:

```sh
ICEDCAL_SNAPSHOT=/tmp/month.png ICEDCAL_SNAPSHOT_STEPS="m" cargo run -p icedcal-app -- --demo
```

Steps are keys (`m`, `9`, `?`, `esc`, `del`, `right`, ...), `select` and `open` (an
event in view; `open:Design` takes the first whose title starts with "Design"), `remind`
(add a reminder in the editor), `tasks` (show the task list), `task:TEXT` and
`done:TEXT` (open or tick off the first task starting with TEXT), `newtask`, `showdone`, `theme:N`, `settings:general|accounts|calendars|new`,
`newcal`, `renamecal` and `delcal` (the first calendar), `type:TEXT` (into the new
calendar's name or the rename field; `_` for spaces), `wait:MS` and `resize:WxH`; `ICEDCAL_SNAPSHOT_WAIT` delays the first step (say, for a first sync).

`scripts/test-radicale.sh` also runs the window's sync (`sync::live`) against Radicale:
uploads, a server change, a conflict, a colour, a move off the account, and reopening;
and a task-only list, with tasks going both ways.

Fonts (SIL OFL 1.1), icons (Lucide, ISC) and the Everforest palette (MIT) are bundled;
their licences are in `crates/icedcal-app/assets/licenses`.

### Not done yet

- A calendar's kind (events, tasks) is set when it is made; servers do not change it.
- Only username and password logins (HTTP Basic). No OAuth, so Google Calendar is out.
- Changes not yet uploaded are lost if their account is removed from `config.toml`.
- Keyboard focus inside the grids: Tab does not walk through events, and arrow keys do not
  move the selection. Events are reached with the pointer or through search.
- Tasks: subtasks (`RELATED-TO`), percent done, start dates in the editor, and dragging
  tasks on the grids. All of these are kept when read.
- Dragging all-day events, and dragging in the month grid. Both open the editor on
  double-click instead.

## CI and releases

Every push to `main` and every pull request runs `.github/workflows/ci.yml`:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings   # Linux
cargo test --workspace --locked                                  # Linux
cargo deny check      # advisories, licences, bans, sources (deny.toml)
cargo vet --locked    # supply-chain audits (supply-chain/)
```

`cargo vet` trusts the audits of Mozilla, Google, the Bytecode Alliance, ISRG, Zcash and
Embark; crates nobody has audited yet are listed as exemptions in
`supply-chain/config.toml`. After adding or updating a dependency, `cargo vet` says what
needs auditing (`cargo vet certify`) or exempting (`cargo vet regenerate exemptions`).
`deny.toml` ignores two advisories, that `chrono` and `chrono-tz` are unmaintained, until
the move to another date-time crate.

Pushing a tag `vX.Y.Z` that matches the version in `Cargo.toml`, on a commit CI has
passed, runs `.github/workflows/release.yml`. It drafts a GitHub release to check and
publish, with these for x86_64 and aarch64 Linux:

| File | Made by | For |
| --- | --- | --- |
| `icedcal-vX.Y.Z-<target>.deb` | cargo-packager | Debian, Ubuntu |
| `icedcal-vX.Y.Z-<target>.rpm` | cargo-generate-rpm | Fedora, openSUSE |
| `icedcal-vX.Y.Z-<target>.PKGBUILD` + `.pkg.tar.gz` | cargo-packager | Arch: `makepkg -si` next to both |
| `icedcal-vX.Y.Z-<target>.flatpak` | `packaging/flatpak/build.sh` | any Linux: `flatpak install --user FILE` |

Every file is listed in `SHA256SUMS` and signed with cosign; `release.yml` shows how to
verify. On NixOS, `flake.nix` builds from source (`nix run github:iamwehi/IcedCal`, or
its `overlays.default` in a configuration); the release checks that it builds. In a
checkout, build it with `nix build "path:$PWD"`: this repository uses SHA-256 object
IDs, which Nix cannot read, so `nix build .` fails.

The cargo-packager and cargo-generate-rpm settings are in `crates/icedcal-app/Cargo.toml`;
icons, the desktop entry, the Flatpak manifest and the Nix package are in `packaging/`.
Releases do not include a macOS app; to make one locally:

```sh
cargo install cargo-packager --locked
cargo build --release -p icedcal-app --target aarch64-apple-darwin
CI=true cargo packager --release -p icedcal-app --target aarch64-apple-darwin --formats dmg --out-dir "$PWD/dist"
```

(`CI=true` skips arranging the DMG window through Finder, which needs permission to
control Finder.) The Linux builds use the glibc of GitHub's `ubuntu-latest` runner, so the
.deb and .rpm need a distribution at least as new; the Flatpak runs anywhere.
