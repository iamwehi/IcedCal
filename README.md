# IcedCal

A desktop calendar app. `icedcal-core` speaks CalDAV and handles iCalendar data;
`icedcal-app` is the window, built with [iced](https://iced.rs) from the Everforest
Calendar design in `design/`.

```sh
cargo run -p icedcal-app --release            # your calendars
cargo run -p icedcal-app --release -- --demo  # a sample week in memory; nothing is saved
```

## `crates/icedcal-core`

| Module | What it does |
| --- | --- |
| `ical` | Lossless iCalendar parser/serializer (folding, escaping, RFC 6868 params), typed `IcalTime` (all-day / floating / UTC / TZID), `IcalDuration`, `RecurRule`, TZID resolution (IANA, vendor-prefixed, Windows names), VTIMEZONE generation |
| `model` | `Item` (VEVENT / VTODO) with typed getters/setters that edit the component in place, so attendees, alarms and other clients' X- properties survive; `CalendarObject` = one resource (master + overrides + VTIMEZONEs) |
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

- Local persistence: `sync` returns changes and a `SyncState`; nothing stores them yet.
- Credentials storage (keychain), OAuth for Google, Digest auth.
- Alarms (VALARM is preserved but not modelled), attendees and scheduling (iTIP).
- `RANGE=THISANDFUTURE` is not emitted; "this and following" always splits the series,
  which every server understands.
- Free/busy and server-side expansion are not used; recurrence is expanded locally.

## `crates/icedcal-app`

The design handoff (`design/`) is implemented as specified: the time grid with both zoom
axes and their anchors, the month grid, the sidebar, the event popover, the editor with
custom recurrence, the "which events?" dialog for repeating events, search, undo, toasts,
the keyboard shortcut sheet and all six themes. Event data goes through `icedcal-core`:
occurrences come from its expansion, and every change is one of its scoped edits.

| Module | What it does |
| --- | --- |
| `app` | State, messages, `update`: navigation, zoom, edits, undo (50 steps), keys |
| `view` | Toolbar, sidebar, popover, search results, dialogs, toast |
| `timegrid`, `monthgrid` | The two grids, drawn on canvases with their own hit testing, drag and resize |
| `editor` | The event editor |
| `store` | Calendars and events on disk, one `.ics` file per event |
| `rules` | The editor's recurrence model, to and from `RRULE` |
| `layout` | Overlap columns and all-day lanes |
| `paint`, `style`, `widgets`, `theme` | Drawing helpers, widget styles, the shared controls, and the design tokens (`theme.rs` is the handoff's, unchanged) |

Data lives in the platform data directory (`~/Library/Application Support/IcedCal` on a
Mac); set `ICEDCAL_DATA_DIR` to use another. It holds `settings.json`, `calendars.json`
and `events/<calendar>/<uid>.ics`. On first run there are two empty calendars,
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

Steps are keys (`m`, `9`, `?`, `esc`, `right`, ...), `select` and `open` (an event in
view), `theme:N` and `resize:WxH`.

Fonts (SIL OFL 1.1), icons (Lucide, ISC) and the Everforest palette (MIT) are bundled;
their licences are in `crates/icedcal-app/assets/licenses`.

### Not done yet

- CalDAV accounts: the window works on local calendars only. Connecting `store` to
  `caldav` sync needs account settings and credential storage, which the design does not
  cover yet.
- Keyboard focus inside the grids: Tab does not walk through events, and arrow keys do not
  move the selection. Events are reached with the pointer or through search.
- Dragging all-day events, and dragging in the month grid. Both open the editor on
  double-click instead.
