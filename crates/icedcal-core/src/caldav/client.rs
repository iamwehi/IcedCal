//! An async CalDAV (RFC 4791) client.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, LOCATION};
use reqwest::{Method, StatusCode};
use url::Url;

use super::xml::{self, APPLE_ICAL, CALDAV, CALSERVER, DAV, Element, Multistatus, XmlError};
use crate::edit::EditOutcome;
use crate::model::{CalendarObject, ItemKind, ObjectError};

const MAX_REDIRECTS: usize = 5;
const MULTIGET_BATCH: usize = 100;

#[derive(Clone, Debug)]
pub enum Credentials {
    None,
    Basic { username: String, password: String },
    Bearer(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("authentication failed")]
    Unauthorized,
    #[error("access to {0} denied")]
    Forbidden(Url),
    #[error("{0} not found")]
    NotFound(Url),
    /// The resource changed on the server since it was fetched (ETag mismatch), or a
    /// resource with that name already exists. Re-fetch and retry.
    #[error("{0} was changed on the server")]
    PreconditionFailed(Url),
    #[error("server returned {status} for {url}: {body}")]
    Status { status: u16, url: Url, body: String },
    #[error(transparent)]
    Xml(#[from] XmlError),
    #[error("invalid calendar data at {href}: {source}")]
    Ical { href: Url, source: ObjectError },
    #[error("no CalDAV service found at {0}")]
    NotCalDav(Url),
    #[error("the server no longer accepts this sync token")]
    InvalidSyncToken,
    #[error("redirect refused: {0}")]
    Redirect(String),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where an account's calendars live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub principal: Url,
    pub calendar_homes: Vec<Url>,
}

/// A calendar collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calendar {
    pub href: Url,
    pub display_name: Option<String>,
    pub description: Option<String>,
    /// As sent by the server, usually `#RRGGBB` or `#RRGGBBAA`.
    pub color: Option<String>,
    pub order: Option<i32>,
    /// Component types this calendar accepts (`VEVENT`, `VTODO`, …); empty means any.
    pub components: Vec<String>,
    /// Changes whenever anything in the calendar changes (calendarserver extension).
    pub ctag: Option<String>,
    /// RFC 6578 sync token; present when the server supports sync-collection.
    pub sync_token: Option<String>,
    pub read_only: bool,
}

impl Calendar {
    pub fn supports(&self, kind: ItemKind) -> bool {
        self.components.is_empty()
            || self
                .components
                .iter()
                .any(|c| c.eq_ignore_ascii_case(kind.component_name()))
    }

    pub fn name(&self) -> String {
        self.display_name.clone().unwrap_or_else(|| {
            self.href
                .path_segments()
                .and_then(|mut s| s.rfind(|s| !s.is_empty()))
                .unwrap_or("Calendar")
                .to_string()
        })
    }
}

/// Properties for a new calendar.
#[derive(Clone, Debug)]
pub struct NewCalendar {
    pub display_name: String,
    pub color: Option<String>,
    pub description: Option<String>,
    /// Empty lets the server decide (usually events and todos).
    pub components: Vec<ItemKind>,
}

/// Calendar property changes. `Some(None)` removes a property.
#[derive(Clone, Debug, Default)]
pub struct CalendarPatch {
    pub display_name: Option<String>,
    pub color: Option<Option<String>>,
    pub description: Option<Option<String>>,
    pub order: Option<i32>,
}

/// A calendar object resource as stored on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteObject {
    pub href: Url,
    pub etag: Option<String>,
    pub ics: String,
}

impl RemoteObject {
    pub fn parse(&self) -> Result<CalendarObject> {
        CalendarObject::parse(&self.ics).map_err(|source| Error::Ical {
            href: self.href.clone(),
            source,
        })
    }
}

/// Result of an RFC 6578 sync-collection report.
#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub changed: Vec<(Url, Option<String>)>,
    pub deleted: Vec<Url>,
    pub sync_token: Option<String>,
}

/// What the client remembers about a calendar between syncs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    pub sync_token: Option<String>,
    pub ctag: Option<String>,
    /// ETag of every object we hold, by href.
    pub etags: HashMap<Url, String>,
}

/// Changes since the last sync.
#[derive(Clone, Debug, Default)]
pub struct SyncChanges {
    /// New or modified objects, with their data.
    pub upserted: Vec<RemoteObject>,
    pub deleted: Vec<Url>,
    /// Store this for the next sync.
    pub state: SyncState,
}

impl SyncChanges {
    pub fn is_empty(&self) -> bool {
        self.upserted.is_empty() && self.deleted.is_empty()
    }
}

/// Where the parts of an [`EditOutcome`] ended up.
#[derive(Clone, Debug, Default)]
pub struct AppliedEdit {
    /// New ETag of the edited resource (`None` if deleted or not reported).
    pub updated_etag: Option<String>,
    pub deleted: bool,
    /// The resource created for a split series.
    pub created: Option<RemoteObject>,
}

struct Reply {
    url: Url,
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn etag(&self) -> Option<String> {
        self.headers
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    }
}

#[derive(Clone)]
pub struct CalDavClient {
    http: reqwest::Client,
    credentials: Credentials,
}

impl std::fmt::Debug for CalDavClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalDavClient").finish_non_exhaustive()
    }
}

impl CalDavClient {
    pub fn new(credentials: Credentials) -> Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("IcedCal/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { http, credentials })
    }

    /// Use your own `reqwest::Client`. It must not follow redirects itself
    /// (`redirect::Policy::none()`): reqwest turns redirected PROPFIND/REPORT requests
    /// into GETs, so this client follows them by hand.
    pub fn with_http_client(http: reqwest::Client, credentials: Credentials) -> Self {
        Self { http, credentials }
    }

    // -- discovery ----------------------------------------------------------

    /// Find the principal and calendar home(s) starting from a server URL, using
    /// `current-user-principal` and the `/.well-known/caldav` bootstrap (RFC 6764).
    pub async fn discover(&self, url: &Url) -> Result<Account> {
        let well_known = url.join("/.well-known/caldav")?;
        let candidates = if url.path() == "/" || url.path().is_empty() {
            vec![well_known, url.clone()]
        } else {
            vec![url.clone(), well_known]
        };

        let mut principal = None;
        // If no candidate could even be reached, say so rather than "not CalDAV".
        let mut unreachable = None;
        let mut answered = false;
        for candidate in candidates {
            match self
                .propfind(
                    &candidate,
                    "0",
                    &prop_body(&[(DAV, "current-user-principal")]),
                )
                .await
            {
                Ok((base, ms)) => {
                    if let Some(p) = ms.responses.iter().find_map(|r| {
                        r.prop(DAV, "current-user-principal")
                            .and_then(|e| e.child(DAV, "href"))
                            .and_then(Element::text_trimmed)
                            .and_then(|h| base.join(h).ok())
                    }) {
                        principal = Some(p);
                        break;
                    }
                }
                Err(e @ Error::Unauthorized) => return Err(e),
                Err(e @ Error::Http(_)) => {
                    unreachable.get_or_insert(e);
                    continue;
                }
                Err(_) => {
                    answered = true;
                    continue;
                }
            }
            answered = true;
        }
        let principal = match (principal, unreachable) {
            (Some(p), _) => p,
            (None, Some(e)) if !answered => return Err(e),
            (None, _) => return Err(Error::NotCalDav(url.clone())),
        };

        let (base, ms) = self
            .propfind(
                &principal,
                "0",
                &prop_body(&[(CALDAV, "calendar-home-set")]),
            )
            .await?;
        let calendar_homes: Vec<Url> = ms
            .responses
            .iter()
            .filter_map(|r| r.prop(CALDAV, "calendar-home-set"))
            .flat_map(|e| e.children(DAV, "href"))
            .filter_map(Element::text_trimmed)
            .filter_map(|h| base.join(h).ok())
            .map(with_trailing_slash)
            .collect();
        if calendar_homes.is_empty() {
            return Err(Error::NotCalDav(url.clone()));
        }
        Ok(Account {
            principal,
            calendar_homes,
        })
    }

    // -- calendars ----------------------------------------------------------

    /// All calendars in a calendar home.
    pub async fn list_calendars(&self, home: &Url) -> Result<Vec<Calendar>> {
        let home = with_trailing_slash(home.clone());
        let (base, ms) = self
            .propfind(&home, "1", &prop_body(CALENDAR_PROPS))
            .await?;
        let mut cals: Vec<Calendar> = ms
            .responses
            .iter()
            .filter(|r| {
                r.prop(DAV, "resourcetype")
                    .is_some_and(|t| t.child(CALDAV, "calendar").is_some())
            })
            .filter_map(|r| base.join(&r.href).ok().map(|href| calendar_from(r, href)))
            .collect();
        cals.sort_by_key(|c| (c.order.unwrap_or(i32::MAX), c.name().to_lowercase()));
        Ok(cals)
    }

    /// Fresh properties (ctag, sync token, …) of one calendar.
    pub async fn get_calendar(&self, href: &Url) -> Result<Calendar> {
        let href = with_trailing_slash(href.clone());
        let (base, ms) = self
            .propfind(&href, "0", &prop_body(CALENDAR_PROPS))
            .await?;
        let r = ms
            .responses
            .first()
            .ok_or_else(|| Error::NotFound(href.clone()))?;
        Ok(calendar_from(r, base.join(&r.href).unwrap_or(href)))
    }

    /// Create a calendar in `home` (MKCALENDAR). Returns its URL.
    pub async fn create_calendar(&self, home: &Url, cal: &NewCalendar) -> Result<Url> {
        let home = with_trailing_slash(home.clone());
        let href = home.join(&format!("{}/", uuid::Uuid::new_v4()))?;
        let mut props = format!(
            "<d:displayname>{}</d:displayname>",
            xml::escape(&cal.display_name)
        );
        if let Some(c) = &cal.color {
            props += &format!("<ic:calendar-color>{}</ic:calendar-color>", xml::escape(c));
        }
        if let Some(d) = &cal.description {
            props += &format!(
                "<c:calendar-description>{}</c:calendar-description>",
                xml::escape(d)
            );
        }
        if !cal.components.is_empty() {
            props += "<c:supported-calendar-component-set>";
            for k in &cal.components {
                props += &format!("<c:comp name=\"{}\"/>", k.component_name());
            }
            props += "</c:supported-calendar-component-set>";
        }
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><c:mkcalendar {NS}><d:set><d:prop>{props}</d:prop></d:set></c:mkcalendar>"#
        );
        let reply = self
            .send("MKCALENDAR", &href, None, Some(body), &[])
            .await?;
        check(&reply, &[201])?;
        Ok(reply.url)
    }

    /// Rename / recolour a calendar (PROPPATCH).
    pub async fn update_calendar(&self, href: &Url, patch: &CalendarPatch) -> Result<()> {
        let mut set = String::new();
        let mut remove = String::new();
        if let Some(n) = &patch.display_name {
            set += &format!("<d:displayname>{}</d:displayname>", xml::escape(n));
        }
        match &patch.color {
            Some(Some(c)) => {
                set += &format!("<ic:calendar-color>{}</ic:calendar-color>", xml::escape(c))
            }
            Some(None) => remove += "<ic:calendar-color/>",
            None => {}
        }
        match &patch.description {
            Some(Some(d)) => {
                set += &format!(
                    "<c:calendar-description>{}</c:calendar-description>",
                    xml::escape(d)
                )
            }
            Some(None) => remove += "<c:calendar-description/>",
            None => {}
        }
        if let Some(o) = patch.order {
            set += &format!("<ic:calendar-order>{o}</ic:calendar-order>");
        }
        if set.is_empty() && remove.is_empty() {
            return Ok(());
        }
        let mut body = format!(r#"<?xml version="1.0" encoding="utf-8"?><d:propertyupdate {NS}>"#);
        if !set.is_empty() {
            body += &format!("<d:set><d:prop>{set}</d:prop></d:set>");
        }
        if !remove.is_empty() {
            body += &format!("<d:remove><d:prop>{remove}</d:prop></d:remove>");
        }
        body += "</d:propertyupdate>";
        let reply = self.send("PROPPATCH", href, None, Some(body), &[]).await?;
        check(&reply, &[200, 207])?;
        if reply.status.as_u16() == 207 {
            let ms = xml::parse_multistatus(&reply.body)?;
            if let Some(code) = ms
                .responses
                .iter()
                .flat_map(|r| r.propstats.iter().map(|(s, _)| *s))
                .find(|s| !(200..300).contains(s))
            {
                return Err(Error::Status {
                    status: code,
                    url: href.clone(),
                    body: "property update rejected".into(),
                });
            }
        }
        Ok(())
    }

    pub async fn delete_calendar(&self, href: &Url) -> Result<()> {
        let reply = self.send("DELETE", href, None, None, &[]).await?;
        check(&reply, &[200, 204])?;
        Ok(())
    }

    // -- objects ------------------------------------------------------------

    /// Objects of `kind` (or all kinds) in a calendar, optionally only those with an
    /// occurrence overlapping `range` (the server expands recurrences for this).
    pub async fn fetch_objects(
        &self,
        calendar: &Url,
        kind: Option<ItemKind>,
        range: Option<(DateTime<Utc>, DateTime<Utc>)>,
    ) -> Result<Vec<RemoteObject>> {
        let calendar = with_trailing_slash(calendar.clone());
        let time_range = range
            .map(|(s, e)| {
                format!(
                    r#"<c:time-range start="{}" end="{}"/>"#,
                    s.format("%Y%m%dT%H%M%SZ"),
                    e.format("%Y%m%dT%H%M%SZ")
                )
            })
            .unwrap_or_default();
        let inner = match kind {
            Some(k) => format!(
                r#"<c:comp-filter name="{}">{time_range}</c:comp-filter>"#,
                k.component_name()
            ),
            None => String::new(),
        };
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><c:calendar-query {NS}><d:prop><d:getetag/><c:calendar-data/></d:prop><c:filter><c:comp-filter name="VCALENDAR">{inner}</c:comp-filter></c:filter></c:calendar-query>"#
        );
        let (base, ms) = self.report(&calendar, "1", body).await?;
        Ok(objects_from(&base, &ms))
    }

    /// Fetch specific objects by href (calendar-multiget), in batches.
    pub async fn multiget(&self, calendar: &Url, hrefs: &[Url]) -> Result<Vec<RemoteObject>> {
        let calendar = with_trailing_slash(calendar.clone());
        let mut out = Vec::with_capacity(hrefs.len());
        for chunk in hrefs.chunks(MULTIGET_BATCH) {
            let list: String = chunk
                .iter()
                .map(|h| format!("<d:href>{}</d:href>", xml::escape(h.path())))
                .collect();
            let body = format!(
                r#"<?xml version="1.0" encoding="utf-8"?><c:calendar-multiget {NS}><d:prop><d:getetag/><c:calendar-data/></d:prop>{list}</c:calendar-multiget>"#
            );
            let (base, ms) = self.report(&calendar, "1", body).await?;
            out.extend(objects_from(&base, &ms));
        }
        Ok(out)
    }

    /// The href and ETag of every object in a calendar, without data.
    pub async fn list_etags(&self, calendar: &Url) -> Result<Vec<(Url, String)>> {
        let calendar = with_trailing_slash(calendar.clone());
        let (base, ms) = self
            .propfind(
                &calendar,
                "1",
                &prop_body(&[(DAV, "getetag"), (DAV, "resourcetype")]),
            )
            .await?;
        Ok(ms
            .responses
            .iter()
            .filter(|r| {
                r.prop(DAV, "resourcetype")
                    .is_none_or(|t| t.child(DAV, "collection").is_none())
            })
            .filter_map(|r| {
                let href = base.join(&r.href).ok()?;
                Some((href, r.prop_text(DAV, "getetag")?))
            })
            .collect())
    }

    /// RFC 6578 sync-collection. With `None` the server lists every member.
    pub async fn sync_collection(&self, calendar: &Url, token: Option<&str>) -> Result<SyncReport> {
        let calendar = with_trailing_slash(calendar.clone());
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><d:sync-collection {NS}><d:sync-token>{}</d:sync-token><d:sync-level>1</d:sync-level><d:prop><d:getetag/></d:prop></d:sync-collection>"#,
            xml::escape(token.unwrap_or(""))
        );
        let reply = self
            .send("REPORT", &calendar, Some("0"), Some(body), &[])
            .await?;
        if matches!(reply.status.as_u16(), 400 | 403 | 409 | 412)
            && reply.body.contains("valid-sync-token")
        {
            return Err(Error::InvalidSyncToken);
        }
        check(&reply, &[207])?;
        let ms = xml::parse_multistatus(&reply.body)?;
        let mut report = SyncReport {
            sync_token: ms.sync_token.clone(),
            ..Default::default()
        };
        for r in &ms.responses {
            let Ok(href) = reply.url.join(&r.href) else {
                continue;
            };
            if same_resource(&href, &calendar) {
                continue;
            }
            if r.status == Some(404) {
                report.deleted.push(href);
            } else {
                report.changed.push((href, r.prop_text(DAV, "getetag")));
            }
        }
        Ok(report)
    }

    pub async fn get_object(&self, href: &Url) -> Result<RemoteObject> {
        let reply = self.send("GET", href, None, None, &[]).await?;
        check(&reply, &[200])?;
        Ok(RemoteObject {
            href: reply.url.clone(),
            etag: reply.etag(),
            ics: reply.body,
        })
    }

    /// Upload a new object. Fails with [`Error::PreconditionFailed`] if one with the
    /// same name already exists. The returned ETag is `None` when the server did not
    /// report one (it changed the data); fetch the object again if you need it.
    pub async fn create_object(
        &self,
        calendar: &Url,
        obj: &CalendarObject,
    ) -> Result<RemoteObject> {
        let calendar = with_trailing_slash(calendar.clone());
        let href = calendar.join(&object_file_name(obj))?;
        let ics = obj.to_ics();
        let reply = self
            .send_ics(&href, ics.clone(), &[("If-None-Match", "*".into())])
            .await?;
        check(&reply, &[200, 201, 204])?;
        Ok(RemoteObject {
            href,
            etag: reply.etag(),
            ics,
        })
    }

    /// Replace an object. With an ETag the write only happens if the object is
    /// unchanged on the server; otherwise [`Error::PreconditionFailed`].
    pub async fn update_object(
        &self,
        href: &Url,
        etag: Option<&str>,
        obj: &CalendarObject,
    ) -> Result<Option<String>> {
        let headers: Vec<(&str, String)> = etag
            .map(|e| ("If-Match", e.to_string()))
            .into_iter()
            .collect();
        let reply = self.send_ics(href, obj.to_ics(), &headers).await?;
        check(&reply, &[200, 201, 204])?;
        Ok(reply.etag())
    }

    pub async fn delete_object(&self, href: &Url, etag: Option<&str>) -> Result<()> {
        let headers: Vec<(&str, String)> = etag
            .map(|e| ("If-Match", e.to_string()))
            .into_iter()
            .collect();
        let reply = self.send("DELETE", href, None, None, &headers).await?;
        check(&reply, &[200, 204])?;
        Ok(())
    }

    /// Write the result of [`CalendarObject::edit`] / [`CalendarObject::delete`] for the
    /// object at `href` (fetched with `etag`) in `calendar`.
    pub async fn apply_edit(
        &self,
        calendar: &Url,
        href: &Url,
        etag: Option<&str>,
        outcome: &EditOutcome,
    ) -> Result<AppliedEdit> {
        let mut applied = AppliedEdit::default();
        match &outcome.updated {
            Some(obj) => applied.updated_etag = self.update_object(href, etag, obj).await?,
            None => {
                self.delete_object(href, etag).await?;
                applied.deleted = true;
            }
        }
        if let Some(new) = &outcome.created {
            applied.created = Some(self.create_object(calendar, new).await?);
        }
        Ok(applied)
    }

    // -- sync ---------------------------------------------------------------

    /// Bring a local copy of `calendar` up to date.
    ///
    /// Uses sync-collection when the server supports it, falling back to comparing
    /// ETags. `calendar` should be fresh from [`Self::list_calendars`] or
    /// [`Self::get_calendar`]; when its sync token / ctag equals `state`'s, no further
    /// requests are made.
    pub async fn sync(&self, calendar: &Calendar, state: &SyncState) -> Result<SyncChanges> {
        let unchanged = match (&calendar.sync_token, &calendar.ctag) {
            (Some(t), _) => state.sync_token.as_ref() == Some(t),
            (None, Some(c)) => state.ctag.as_ref() == Some(c),
            (None, None) => false,
        };
        if unchanged {
            return Ok(SyncChanges {
                state: state.clone(),
                ..Default::default()
            });
        }

        let mut etags = state.etags.clone();
        let mut to_fetch: Vec<Url> = Vec::new();
        let mut deleted: Vec<Url> = Vec::new();
        let mut new_token = None;

        let report = if calendar.sync_token.is_some() {
            match self
                .sync_collection(&calendar.href, state.sync_token.as_deref())
                .await
            {
                Ok(r) => Some((r, state.sync_token.is_none())),
                Err(Error::InvalidSyncToken) => {
                    Some((self.sync_collection(&calendar.href, None).await?, true))
                }
                // Advertised but broken: fall back to ETags.
                Err(Error::Status { .. }) | Err(Error::Xml(_)) => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };

        match report {
            Some((report, full)) => {
                new_token = report.sync_token.clone();
                let mut seen = HashSet::new();
                for (href, etag) in report.changed {
                    seen.insert(href.clone());
                    if etag.is_none() || etags.get(&href) != etag.as_ref() {
                        to_fetch.push(href);
                    }
                }
                deleted.extend(report.deleted);
                if full {
                    // A full listing: anything we hold that is not in it is gone.
                    deleted.extend(etags.keys().filter(|h| !seen.contains(*h)).cloned());
                }
            }
            None => {
                let listed = self.list_etags(&calendar.href).await?;
                let seen: HashSet<&Url> = listed.iter().map(|(h, _)| h).collect();
                deleted.extend(etags.keys().filter(|h| !seen.contains(h)).cloned());
                for (href, etag) in &listed {
                    if etags.get(href) != Some(etag) {
                        to_fetch.push(href.clone());
                    }
                }
            }
        }

        for d in &deleted {
            etags.remove(d);
        }
        let upserted = if to_fetch.is_empty() {
            Vec::new()
        } else {
            self.multiget(&calendar.href, &to_fetch).await?
        };
        for o in &upserted {
            match &o.etag {
                Some(e) => {
                    etags.insert(o.href.clone(), e.clone());
                }
                None => {
                    etags.remove(&o.href);
                }
            }
        }
        deleted.sort();
        deleted.dedup();
        Ok(SyncChanges {
            upserted,
            deleted,
            state: SyncState {
                sync_token: new_token.or_else(|| calendar.sync_token.clone()),
                ctag: calendar.ctag.clone(),
                etags,
            },
        })
    }

    // -- transport ----------------------------------------------------------

    async fn propfind(&self, url: &Url, depth: &str, body: &str) -> Result<(Url, Multistatus)> {
        let reply = self
            .send("PROPFIND", url, Some(depth), Some(body.to_string()), &[])
            .await?;
        check(&reply, &[207])?;
        Ok((reply.url, xml::parse_multistatus(&reply.body)?))
    }

    async fn report(&self, url: &Url, depth: &str, body: String) -> Result<(Url, Multistatus)> {
        let reply = self
            .send("REPORT", url, Some(depth), Some(body), &[])
            .await?;
        check(&reply, &[207])?;
        Ok((reply.url, xml::parse_multistatus(&reply.body)?))
    }

    async fn send_ics(&self, url: &Url, ics: String, headers: &[(&str, String)]) -> Result<Reply> {
        let mut h: Vec<(&str, String)> = headers.to_vec();
        h.push(("Content-Type", "text/calendar; charset=utf-8".into()));
        self.send_raw("PUT", url, None, Some(ics), &h).await
    }

    async fn send(
        &self,
        method: &str,
        url: &Url,
        depth: Option<&str>,
        xml_body: Option<String>,
        headers: &[(&str, String)],
    ) -> Result<Reply> {
        let mut h: Vec<(&str, String)> = headers.to_vec();
        if xml_body.is_some() {
            h.push(("Content-Type", "application/xml; charset=utf-8".into()));
        }
        self.send_raw(method, url, depth, xml_body, &h).await
    }

    async fn send_raw(
        &self,
        method: &str,
        url: &Url,
        depth: Option<&str>,
        body: Option<String>,
        headers: &[(&str, String)],
    ) -> Result<Reply> {
        let method = Method::from_bytes(method.as_bytes()).expect("valid method name");
        let mut url = url.clone();
        for _ in 0..=MAX_REDIRECTS {
            let mut req = self.http.request(method.clone(), url.clone());
            req = match &self.credentials {
                Credentials::None => req,
                Credentials::Basic { username, password } => {
                    req.basic_auth(username, Some(password))
                }
                Credentials::Bearer(t) => req.bearer_auth(t),
            };
            if let Some(d) = depth {
                req = req.header("Depth", d);
            }
            for (k, v) in headers {
                req = req.header(*k, v);
            }
            if let Some(b) = &body {
                req = req.body(b.clone());
            }
            let resp = req.send().await?;
            let status = resp.status();
            if status.is_redirection() && status != StatusCode::NOT_MODIFIED {
                let loc = resp
                    .headers()
                    .get(LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .ok_or_else(|| Error::Redirect("redirect without Location".into()))?;
                let next = url.join(loc)?;
                if url.scheme() == "https" && next.scheme() != "https" {
                    return Err(Error::Redirect(format!(
                        "{url} redirected to insecure {next}"
                    )));
                }
                url = next;
                continue;
            }
            let headers = resp.headers().clone();
            let body = resp.text().await?;
            return Ok(Reply {
                url,
                status,
                headers,
                body,
            });
        }
        Err(Error::Redirect(format!("too many redirects from {url}")))
    }
}

const NS: &str = r#"xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:ic="http://apple.com/ns/ical/""#;

const CALENDAR_PROPS: &[(&str, &str)] = &[
    (DAV, "resourcetype"),
    (DAV, "displayname"),
    (DAV, "sync-token"),
    (DAV, "current-user-privilege-set"),
    (CALDAV, "calendar-description"),
    (CALDAV, "supported-calendar-component-set"),
    (CALSERVER, "getctag"),
    (APPLE_ICAL, "calendar-color"),
    (APPLE_ICAL, "calendar-order"),
];

fn prop_body(props: &[(&str, &str)]) -> String {
    let inner: String = props
        .iter()
        .map(|(ns, name)| {
            let prefix = match *ns {
                DAV => "d",
                CALDAV => "c",
                CALSERVER => "cs",
                _ => "ic",
            };
            format!("<{prefix}:{name}/>")
        })
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><d:propfind {NS}><d:prop>{inner}</d:prop></d:propfind>"#
    )
}

fn calendar_from(r: &xml::Response, href: Url) -> Calendar {
    let privileges = r.prop(DAV, "current-user-privilege-set");
    let read_only = privileges.is_some_and(|set| {
        !set.children(DAV, "privilege").any(|p| {
            ["write", "write-content", "all", "bind"]
                .iter()
                .any(|w| p.child(DAV, w).is_some())
        })
    });
    Calendar {
        href: with_trailing_slash(href),
        display_name: r.prop_text(DAV, "displayname"),
        description: r.prop_text(CALDAV, "calendar-description"),
        color: r.prop_text(APPLE_ICAL, "calendar-color"),
        order: r
            .prop_text(APPLE_ICAL, "calendar-order")
            .and_then(|o| o.parse().ok()),
        components: r
            .prop(CALDAV, "supported-calendar-component-set")
            .map(|s| {
                s.children(CALDAV, "comp")
                    .filter_map(|c| c.attr("name"))
                    .map(str::to_ascii_uppercase)
                    .collect()
            })
            .unwrap_or_default(),
        ctag: r.prop_text(CALSERVER, "getctag"),
        sync_token: r.prop_text(DAV, "sync-token"),
        read_only,
    }
}

fn objects_from(base: &Url, ms: &Multistatus) -> Vec<RemoteObject> {
    ms.responses
        .iter()
        .filter_map(|r| {
            let ics = r.prop(CALDAV, "calendar-data")?.text.clone();
            Some(RemoteObject {
                href: base.join(&r.href).ok()?,
                etag: r.prop_text(DAV, "getetag"),
                ics,
            })
        })
        .collect()
}

fn check(reply: &Reply, ok: &[u16]) -> Result<()> {
    let code = reply.status.as_u16();
    if ok.contains(&code) {
        return Ok(());
    }
    Err(match code {
        401 => Error::Unauthorized,
        403 => Error::Forbidden(reply.url.clone()),
        404 => Error::NotFound(reply.url.clone()),
        412 => Error::PreconditionFailed(reply.url.clone()),
        _ => Error::Status {
            status: code,
            url: reply.url.clone(),
            body: reply.body.chars().take(500).collect(),
        },
    })
}

fn with_trailing_slash(mut u: Url) -> Url {
    if !u.path().ends_with('/') {
        let p = format!("{}/", u.path());
        u.set_path(&p);
    }
    u
}

fn same_resource(a: &Url, b: &Url) -> bool {
    a.path().trim_end_matches('/') == b.path().trim_end_matches('/') && a.host() == b.host()
}

/// `<uid>.ics` when the UID is URL-safe, otherwise a fresh UUID.
fn object_file_name(obj: &CalendarObject) -> String {
    match obj.uid() {
        Some(uid)
            if !uid.is_empty()
                && uid.len() <= 200
                && uid
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) =>
        {
            format!("{uid}.ics")
        }
        _ => format!("{}.ics", uuid::Uuid::new_v4()),
    }
}
