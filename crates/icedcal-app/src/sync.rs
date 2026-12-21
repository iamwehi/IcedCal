//! One run against an account's server: send what changed here, then bring every
//! calendar up to date. It works on a copy of what it needs and returns a [`Report`];
//! the window applies that on its own thread (`App::synced`).
//!
//! Conflicts go to the server: an upload that finds the event changed there (a failed
//! `If-Match`) is dropped, and the same run fetches the server's copy.

use std::collections::HashMap;

use icedcal_core::caldav::{
    CalDavClient, CalendarPatch, Credentials, Error, NewCalendar, SyncState,
};
use icedcal_core::{CalendarObject, ItemKind};
use url::Url;

use crate::config::AccountDef;
use crate::store::{CalState, Remote, ServerCalendar, Store, Tombstone, remote_calendar_id};

/// Everything one run needs, copied out of the store.
pub struct Job {
    pub account: String,
    pub def: AccountDef,
    /// Sync state of the calendars already known, by address.
    pub states: HashMap<String, CalState>,
    pub uploads: Vec<Upload>,
    pub deletes: Vec<Tombstone>,
    /// Names and colours given here, for the server.
    pub patches: Vec<Patch>,
}

/// A calendar's new name or colour, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub calendar: String,
    pub href: String,
    pub name: Option<String>,
    pub color: Option<String>,
}

pub struct Upload {
    pub entry: String,
    pub rev: u64,
    pub calendar_href: String,
    pub remote: Option<Remote>,
    pub obj: CalendarObject,
}

#[derive(Clone, Debug)]
pub enum Uploaded {
    Stored(Remote),
    /// The server had a newer copy, at this address.
    Lost(String),
    /// The server no longer has the event.
    Gone,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub account: String,
    /// The account's calendars, if they could be listed.
    pub calendars: Option<Vec<ServerCalendar>>,
    pub uploads: Vec<(String, u64, Uploaded)>,
    pub deleted: Vec<Tombstone>,
    /// The patches the server has now (or that had no calendar left to go to).
    pub patched: Vec<Patch>,
    pub pulled: Vec<Pulled>,
    /// Why the run stopped early. What it finished before is still in the report.
    pub error: Option<String>,
}

/// One calendar's changes from the server.
#[derive(Clone, Debug)]
pub struct Pulled {
    pub href: String,
    pub upserted: Vec<(String, Option<String>, CalendarObject)>,
    pub deleted: Vec<String>,
    pub state: CalState,
    /// Objects the server holds that could not be read.
    pub unreadable: usize,
}

impl Job {
    /// What `account` has to do, from the store.
    pub fn from_store(store: &Store, def: &AccountDef) -> Job {
        let account = def.id();
        let mine = |cal: &str| {
            store
                .calendar(cal)
                .filter(|c| c.account.as_deref() == Some(account.as_str()))
        };
        let states = store
            .calendars
            .iter()
            .filter(|c| c.account.as_deref() == Some(account.as_str()))
            .filter_map(|c| Some((c.href.clone()?, store.sync_state(&c.id))))
            .collect();
        let uploads = store
            .dirty()
            .filter_map(|e| {
                let cal = mine(&e.calendar)?;
                Some(Upload {
                    entry: e.id.clone(),
                    rev: store.rev(&e.id),
                    calendar_href: cal.href.clone()?,
                    remote: store.remote(&e.id).cloned(),
                    obj: e.obj.clone(),
                })
            })
            .collect();
        let patches = store
            .calendars
            .iter()
            .filter(|c| c.account.as_deref() == Some(account.as_str()))
            .filter(|c| c.color_unsent || c.name_unsent)
            .filter_map(|c| {
                Some(Patch {
                    calendar: c.id.clone(),
                    href: c.href.clone()?,
                    name: c.name_unsent.then(|| c.name.clone()),
                    color: c.color_unsent.then(|| server_color(c.color)),
                })
            })
            .collect();
        Job {
            account: account.clone(),
            def: def.clone(),
            states,
            uploads,
            deletes: store.tombstones(&account),
            patches,
        }
    }
}

pub async fn run(job: Job) -> Report {
    let mut report = Report {
        account: job.account.clone(),
        ..Report::default()
    };
    if let Err(e) = steps(job, &mut report).await {
        report.error = Some(describe(&e));
    }
    report
}

// caldav::Error is large (it carries URLs), but this returns it once per sync, not in a loop.
#[allow(clippy::result_large_err)]
async fn steps(job: Job, report: &mut Report) -> Result<(), Error> {
    let start = Url::parse(job.def.url.trim())?;
    let client = CalDavClient::new(Credentials::Basic {
        username: job.def.username.clone(),
        password: job.def.password.clone(),
    })?;

    let account = client.discover(&start).await?;
    let mut calendars = Vec::new();
    for home in &account.calendar_homes {
        for c in client.list_calendars(home).await? {
            let useful = c.supports(ItemKind::Event) || c.supports(ItemKind::Todo);
            if useful
                && !calendars
                    .iter()
                    .any(|k: &icedcal_core::caldav::Calendar| k.href == c.href)
            {
                calendars.push(c);
            }
        }
    }
    calendars.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.name().cmp(&b.name())));
    report.calendars = Some(
        calendars
            .iter()
            .map(|c| ServerCalendar {
                href: c.href.to_string(),
                name: c.name(),
                color: c.color.clone(),
                read_only: c.read_only,
                events: c.supports(ItemKind::Event),
                todos: c.supports(ItemKind::Todo),
            })
            .collect(),
    );
    let on_server = |href: &str| calendars.iter().any(|c| c.href.as_str() == href);
    let mut states = job.states;

    for p in job.patches {
        if on_server(&p.href) {
            let patch = CalendarPatch {
                display_name: p.name.clone(),
                color: p.color.clone().map(Some),
                ..CalendarPatch::default()
            };
            client
                .update_calendar(&Url::parse(&p.href)?, &patch)
                .await?;
        }
        report.patched.push(p);
    }

    // Deletes first: a move between calendars deletes here and creates there.
    for t in job.deletes {
        let href = Url::parse(&t.href)?;
        match client.delete_object(&href, t.etag.as_deref()).await {
            Ok(()) | Err(Error::NotFound(_)) => {}
            // Changed on the server since: it stays, and comes back with this sync.
            Err(Error::PreconditionFailed(_)) => forget(&mut states, &t.href),
            Err(e) => return Err(e),
        }
        report.deleted.push(t);
    }

    for u in job.uploads {
        if !on_server(&u.calendar_href) {
            continue;
        }
        let result = match &u.remote {
            Some(r) => match client
                .update_object(&Url::parse(&r.href)?, r.etag.as_deref(), &u.obj)
                .await
            {
                Ok(etag) => Uploaded::Stored(Remote {
                    href: r.href.clone(),
                    etag,
                }),
                Err(Error::PreconditionFailed(_)) => Uploaded::Lost(r.href.clone()),
                Err(Error::NotFound(_)) => Uploaded::Gone,
                Err(e) => return Err(e),
            },
            None => match client
                .create_object(&Url::parse(&u.calendar_href)?, &u.obj)
                .await
            {
                Ok(o) => Uploaded::Stored(Remote {
                    href: o.href.to_string(),
                    etag: o.etag,
                }),
                Err(Error::PreconditionFailed(href)) => Uploaded::Lost(href.to_string()),
                Err(e) => return Err(e),
            },
        };
        let state = states.entry(u.calendar_href.clone()).or_default();
        match &result {
            Uploaded::Stored(Remote {
                href,
                etag: Some(etag),
            }) => {
                state.etags.insert(href.clone(), etag.clone());
            }
            // No ETag back means the server changed what it stored: fetch it again.
            Uploaded::Stored(Remote { href, etag: None }) | Uploaded::Lost(href) => {
                forget(&mut states, href)
            }
            Uploaded::Gone => {}
        }
        report.uploads.push((u.entry, u.rev, result));
    }

    for cal in &calendars {
        let href = cal.href.to_string();
        let state = states.remove(&href).unwrap_or_default();
        let changes = client.sync(cal, &to_core(&state)).await?;
        let mut pulled = Pulled {
            href,
            upserted: Vec::new(),
            deleted: changes.deleted.iter().map(Url::to_string).collect(),
            state: from_core(&changes.state),
            unreadable: 0,
        };
        for o in &changes.upserted {
            match o.parse() {
                Ok(obj) => pulled
                    .upserted
                    .push((o.href.to_string(), o.etag.clone(), obj)),
                Err(_) => pulled.unreadable += 1,
            }
        }
        report.pulled.push(pulled);
    }
    Ok(())
}

/// What taking in a report found worth telling.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// Changes made here that lost to the server's copy.
    pub lost: usize,
    /// Server objects that could not be read.
    pub unreadable: usize,
}

/// Apply what a run did and found to the store.
pub fn take(store: &mut Store, report: &Report) -> Taken {
    let id = &report.account;
    let mut taken = Taken::default();
    if let Some(listed) = &report.calendars {
        store.server_calendars(id, listed);
    }
    for p in &report.patched {
        store.patch_sent(&p.calendar, p.name.as_deref(), p.color.is_some());
    }
    for t in &report.deleted {
        store.deleted_upstream(t);
    }
    for (entry, rev, result) in &report.uploads {
        match result {
            Uploaded::Stored(r) => store.uploaded(entry, *rev, r.clone()),
            Uploaded::Lost(href) => {
                taken.lost += 1;
                store.lost(entry, href.clone());
            }
            Uploaded::Gone => {
                taken.lost += 1;
                store.gone(entry);
            }
        }
    }
    for p in &report.pulled {
        let cal = remote_calendar_id(id, &p.href);
        if store.calendar(&cal).is_none() {
            continue;
        }
        for (href, etag, obj) in &p.upserted {
            store.server_put(&cal, href, etag.clone(), obj.clone());
        }
        for href in &p.deleted {
            store.server_delete(&cal, href);
        }
        taken.unreadable += p.unreadable;
        store.set_sync_state(&cal, p.state.clone());
    }
    store.flush_book();
    taken
}

/// A calendar colour as the server keeps it. A theme colour goes as its dark-theme
/// mark, as other apps cannot follow the theme.
pub fn server_color(t: crate::colors::Tint) -> String {
    match t {
        crate::colors::Tint::Rgb(rgb) => crate::colors::hex(rgb),
        named => crate::colors::hex(named.mark(crate::theme::ThemeId::Dark.palette())),
    }
}

// -- calendars and accounts, one request at a time --------------------------------------
//
// Unlike edits to events, these do not wait for a sync: the answer is shown at once.

#[allow(clippy::result_large_err)]
fn client_for(def: &AccountDef) -> Result<CalDavClient, Error> {
    CalDavClient::new(Credentials::Basic {
        username: def.username.clone(),
        password: def.password.clone(),
    })
}

/// Whether an account's address and login work: the number of calendars found.
pub async fn check(def: AccountDef) -> Result<usize, String> {
    #[allow(clippy::result_large_err)]
    async fn go(def: &AccountDef) -> Result<usize, Error> {
        let client = client_for(def)?;
        let account = client.discover(&Url::parse(def.url.trim())?).await?;
        let mut n = 0;
        for home in &account.calendar_homes {
            n += client
                .list_calendars(home)
                .await?
                .iter()
                .filter(|c| c.supports(ItemKind::Event) || c.supports(ItemKind::Todo))
                .count();
        }
        Ok(n)
    }
    go(&def).await.map_err(|e| describe(&e))
}

/// Make a calendar on an account's server: its address.
pub async fn create_calendar(def: AccountDef, new: NewCalendar) -> Result<String, String> {
    #[allow(clippy::result_large_err)]
    async fn go(def: &AccountDef, new: &NewCalendar) -> Result<String, Error> {
        let client = client_for(def)?;
        let account = client.discover(&Url::parse(def.url.trim())?).await?;
        let home = account
            .calendar_homes
            .first()
            .ok_or_else(|| Error::NotCalDav(account.principal.clone()))?;
        Ok(client.create_calendar(home, new).await?.to_string())
    }
    go(&def, &new).await.map_err(|e| describe(&e))
}

/// Delete a calendar on an account's server, with everything in it. One already gone
/// counts as deleted.
pub async fn delete_calendar(def: AccountDef, href: String) -> Result<(), String> {
    #[allow(clippy::result_large_err)]
    async fn go(def: &AccountDef, href: &str) -> Result<(), Error> {
        let client = client_for(def)?;
        match client.delete_calendar(&Url::parse(href)?).await {
            Ok(()) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
    go(&def, &href).await.map_err(|e| describe(&e))
}

/// Drop what is known of `href`, so the next listing fetches it.
fn forget(states: &mut HashMap<String, CalState>, href: &str) {
    for s in states.values_mut() {
        if s.etags.remove(href).is_some() {
            s.sync_token = None;
            s.ctag = None;
        }
    }
}

fn to_core(s: &CalState) -> SyncState {
    SyncState {
        sync_token: s.sync_token.clone(),
        ctag: s.ctag.clone(),
        etags: s
            .etags
            .iter()
            .filter_map(|(h, e)| Some((Url::parse(h).ok()?, e.clone())))
            .collect(),
    }
}

fn from_core(s: &SyncState) -> CalState {
    CalState {
        sync_token: s.sync_token.clone(),
        ctag: s.ctag.clone(),
        etags: s
            .etags
            .iter()
            .map(|(h, e)| (h.to_string(), e.clone()))
            .collect(),
    }
}

/// An error in words for the Settings window.
pub fn describe(e: &Error) -> String {
    match e {
        Error::Unauthorized => "The server did not accept the username or password.".into(),
        Error::Http(e) if e.is_connect() || e.is_timeout() => {
            "The server cannot be reached.".into()
        }
        Error::Http(_) => "The connection to the server failed.".into(),
        Error::NotCalDav(_) => "There are no calendars at this address.".into(),
        Error::Url(_) => "The server address is not a valid URL.".into(),
        Error::Forbidden(_) => "The server refused access.".into(),
        other => {
            let s = other.to_string();
            let mut c = s.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or(s)
        }
    }
}

/// Against a real server: skipped unless `ICEDCAL_TEST_CALDAV_URL` is set, as
/// `scripts/test-radicale.sh` does. Makes its own calendar and deletes it after.
#[cfg(test)]
mod live {
    use super::*;
    use crate::colors::Tint;
    use crate::store::new_object;
    use crate::theme::CalColor;
    use chrono::NaiveDateTime;
    use chrono_tz::Tz;
    use icedcal_core::caldav::NewCalendar;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    async fn round(store: &mut Store, def: &AccountDef) -> Taken {
        let report = run(Job::from_store(store, def)).await;
        assert_eq!(report.error, None);
        take(store, &report)
    }

    fn titles(store: &Store, cal: &str) -> Vec<String> {
        let mut t: Vec<String> = store
            .entries
            .iter()
            .filter(|e| e.calendar == cal)
            .map(|e| e.obj.master().and_then(|m| m.summary()).unwrap_or_default())
            .collect();
        t.sort();
        t
    }

    #[tokio::test]
    async fn rounds_with_a_server() {
        let Ok(url) = std::env::var("ICEDCAL_TEST_CALDAV_URL") else {
            eprintln!("ICEDCAL_TEST_CALDAV_URL not set; skipping");
            return;
        };
        let def = AccountDef {
            name: "Test".into(),
            url,
            username: std::env::var("ICEDCAL_TEST_CALDAV_USER")
                .unwrap_or_else(|_| "icedcal-app".into()),
            password: std::env::var("ICEDCAL_TEST_CALDAV_PASSWORD")
                .unwrap_or_else(|_| "icedcal".into()),
        };
        let client = CalDavClient::new(Credentials::Basic {
            username: def.username.clone(),
            password: def.password.clone(),
        })
        .unwrap();
        let home = client
            .discover(&Url::parse(&def.url).unwrap())
            .await
            .unwrap()
            .calendar_homes[0]
            .clone();
        let cal_url = client
            .create_calendar(
                &home,
                &NewCalendar {
                    display_name: "App test".into(),
                    color: Some("#e69875".into()),
                    description: None,
                    components: vec![],
                },
            )
            .await
            .unwrap();
        let outcome = tokio::spawn(scenario(def, client.clone(), cal_url.clone())).await;
        client.delete_calendar(&cal_url).await.unwrap();
        if let Err(e) = outcome {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    /// A server's task-only list syncs too: it is listed as one, and tasks made and
    /// ticked off here go up, and ones made there come down.
    #[tokio::test]
    async fn task_lists_with_a_server() {
        let Ok(url) = std::env::var("ICEDCAL_TEST_CALDAV_URL") else {
            eprintln!("ICEDCAL_TEST_CALDAV_URL not set; skipping");
            return;
        };
        let def = AccountDef {
            name: "Test".into(),
            url,
            username: std::env::var("ICEDCAL_TEST_CALDAV_USER")
                .unwrap_or_else(|_| "icedcal-tasks".into()),
            password: std::env::var("ICEDCAL_TEST_CALDAV_PASSWORD")
                .unwrap_or_else(|_| "icedcal".into()),
        };
        let client = CalDavClient::new(Credentials::Basic {
            username: def.username.clone(),
            password: def.password.clone(),
        })
        .unwrap();
        let home = client
            .discover(&Url::parse(&def.url).unwrap())
            .await
            .unwrap()
            .calendar_homes[0]
            .clone();
        let new = NewCalendar {
            display_name: "Errands".into(),
            color: None,
            description: None,
            components: vec![icedcal_core::ItemKind::Todo],
        };
        let cal_url = client.create_calendar(&home, &new).await.unwrap();
        let outcome = tokio::spawn(task_scenario(def, client.clone(), cal_url.clone())).await;
        client.delete_calendar(&cal_url).await.unwrap();
        if let Err(e) = outcome {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    /// Calendars made, renamed and deleted from the window, and the login check.
    #[tokio::test]
    async fn manages_calendars_on_a_server() {
        let Ok(url) = std::env::var("ICEDCAL_TEST_CALDAV_URL") else {
            eprintln!("ICEDCAL_TEST_CALDAV_URL not set; skipping");
            return;
        };
        let def = AccountDef {
            name: "Test".into(),
            url,
            username: std::env::var("ICEDCAL_TEST_CALDAV_USER")
                .unwrap_or_else(|_| "icedcal-manage".into()),
            password: std::env::var("ICEDCAL_TEST_CALDAV_PASSWORD")
                .unwrap_or_else(|_| "icedcal".into()),
        };
        let before = check(def.clone()).await.expect("the login works");
        let bad = AccountDef {
            url: "http://127.0.0.1:9/".into(),
            ..def.clone()
        };
        assert_eq!(
            check(bad).await,
            Err("The server cannot be reached.".to_string())
        );

        let href = create_calendar(
            def.clone(),
            NewCalendar {
                display_name: "Made here".into(),
                color: Some(server_color(Tint::Named(CalColor::Blue))),
                description: None,
                components: vec![icedcal_core::ItemKind::Todo],
            },
        )
        .await
        .expect("the calendar is made");
        assert_eq!(check(def.clone()).await, Ok(before + 1));

        let mut store = Store::in_memory(Vec::new(), Vec::new());
        round(&mut store, &def).await;
        let cal = remote_calendar_id(&def.id(), &href);
        let c = store.calendar(&cal).expect("listed").clone();
        assert_eq!(
            (c.name.as_str(), c.events, c.todos),
            ("Made here", false, true)
        );

        store.rename_calendar(&cal, "Renamed");
        round(&mut store, &def).await;
        assert!(!store.calendar(&cal).unwrap().name_unsent);
        let client = client_for(&def).unwrap();
        let there = client.get_calendar(&Url::parse(&href).unwrap()).await;
        assert_eq!(there.unwrap().name(), "Renamed");

        delete_calendar(def.clone(), href.clone()).await.unwrap();
        // Already gone counts as done.
        delete_calendar(def.clone(), href).await.unwrap();
        round(&mut store, &def).await;
        assert!(store.calendar(&cal).is_none());
    }

    async fn task_scenario(def: AccountDef, client: CalDavClient, cal_url: Url) {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let mut store = Store::in_memory(Vec::new(), Vec::new());
        round(&mut store, &def).await;
        let cal = remote_calendar_id(&def.id(), cal_url.as_str());
        let c = store
            .calendar(&cal)
            .expect("the task list is listed")
            .clone();
        assert!(c.todos && !c.events, "a task-only list: {c:?}");

        let id = store.add(
            &cal,
            crate::store::new_task(
                "Buy stamps",
                Some(dt("2026-12-14 00:00")),
                true,
                "",
                None,
                Some(1),
                tz,
            ),
        );
        assert_eq!(round(&mut store, &def).await, Taken::default());
        let href = Url::parse(&store.remote(&id).unwrap().href).unwrap();
        let ics = client.get_object(&href).await.unwrap().ics;
        assert!(
            ics.contains("BEGIN:VTODO") && ics.contains("DUE;VALUE=DATE:20261214"),
            "{ics}"
        );

        let done = store
            .entry(&id)
            .unwrap()
            .obj
            .set_todo_done(None, true, tz)
            .unwrap();
        store.apply(&id, done, None);
        round(&mut store, &def).await;
        assert!(
            client
                .get_object(&href)
                .await
                .unwrap()
                .ics
                .contains("STATUS:COMPLETED")
        );

        let theirs =
            icedcal_core::CalendarObject::new(icedcal_core::Item::new_todo("Post the letter"));
        client.create_object(&cal_url, &theirs).await.unwrap();
        round(&mut store, &def).await;
        let now = chrono::Utc::now();
        let mut open: Vec<String> = store
            .tasks(now, tz)
            .into_iter()
            .filter(|t| !t.task.as_ref().unwrap().is_done())
            .map(|t| t.title)
            .collect();
        open.sort();
        assert_eq!(open, ["Post the letter"]);
    }

    async fn scenario(def: AccountDef, client: CalDavClient, cal_url: Url) {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let dir = std::env::temp_dir().join(format!("icedcal-live-{}", uuid::Uuid::new_v4()));
        let mut store = Store::open(&dir).unwrap();
        let acc = def.id();
        let obj = |t: &str| {
            new_object(
                t,
                dt("2026-12-14 18:00"),
                dt("2026-12-14 19:00"),
                false,
                "",
                "",
                None,
                tz,
            )
        };

        // The calendar turns up, with the server's colour.
        round(&mut store, &def).await;
        let cal = remote_calendar_id(&acc, cal_url.as_str());
        let c = store
            .calendar(&cal)
            .expect("the test calendar is listed")
            .clone();
        assert_eq!(
            (c.name.as_str(), c.color),
            ("App test", Tint::parse("#e69875").unwrap())
        );

        // Made here: it goes up.
        let gym = store.add(&cal, obj("Gym"));
        assert_eq!(round(&mut store, &def).await, Taken::default());
        assert!(store.accounts_to_push().is_empty());
        let href = Url::parse(&store.remote(&gym).unwrap().href).unwrap();
        assert!(
            client
                .get_object(&href)
                .await
                .unwrap()
                .ics
                .contains("SUMMARY:Gym")
        );

        // Changed there: it comes down.
        let mut there = client.get_object(&href).await.unwrap();
        let mut changed = there.parse().unwrap();
        changed.items[0].set_summary(Some("Gym (moved)"));
        let etag = client
            .update_object(&href, there.etag.as_deref(), &changed)
            .await
            .unwrap();
        there.etag = etag;
        assert_eq!(round(&mut store, &def).await, Taken::default());
        assert_eq!(titles(&store, &cal), ["Gym (moved)"]);

        // Changed in both places: the server's copy wins, and says so.
        let mut mine = store.entry(&gym).unwrap().obj.clone();
        mine.items[0].set_summary(Some("Mine"));
        let mut theirs = changed.clone();
        theirs.items[0].set_summary(Some("Theirs"));
        client
            .update_object(&href, there.etag.as_deref(), &theirs)
            .await
            .unwrap();
        store.apply(
            &gym,
            icedcal_core::EditOutcome {
                updated: Some(mine),
                created: None,
            },
            None,
        );
        assert_eq!(round(&mut store, &def).await.lost, 1);
        assert_eq!(titles(&store, &cal), ["Theirs"]);
        assert!(store.accounts_to_push().is_empty());

        // A colour picked here goes up.
        store.set_color(&cal, Tint::Named(CalColor::Purple));
        round(&mut store, &def).await;
        let listed = client.get_calendar(&cal_url).await.unwrap();
        assert!(
            listed
                .color
                .unwrap_or_default()
                .to_lowercase()
                .starts_with("#d699b6")
        );

        // Moved to a calendar on this computer: it leaves the server.
        let run_id = store.add(&cal, obj("Run"));
        round(&mut store, &def).await;
        assert_eq!(client.list_etags(&cal_url).await.unwrap().len(), 2);
        store.move_to(&run_id, "personal");
        round(&mut store, &def).await;
        assert_eq!(client.list_etags(&cal_url).await.unwrap().len(), 1);
        assert_eq!(titles(&store, &cal), ["Theirs"]);

        // Reopening keeps all of it, and a quiet round finds nothing to do.
        let mut store = Store::open(&dir).unwrap();
        assert_eq!(titles(&store, &cal), ["Theirs"]);
        assert_eq!(round(&mut store, &def).await, Taken::default());
        assert_eq!(titles(&store, &cal), ["Theirs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
