//! CalDAV client behaviour against a scripted HTTP server.

use std::collections::HashMap;

use chrono::NaiveDateTime;
use chrono_tz::Tz;
use icedcal_core::caldav::{CalDavClient, Calendar, Credentials, Error, SyncState};
use icedcal_core::{CalendarObject, EditScope, IcalTime, Item, ItemKind, RecurRule};
use url::Url;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn multistatus(inner: &str) -> ResponseTemplate {
    ResponseTemplate::new(207).set_body_raw(
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:ic="http://apple.com/ns/ical/">{inner}</d:multistatus>"#
        ),
        "application/xml; charset=utf-8",
    )
}

fn ok_prop(href: &str, props: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

fn client() -> CalDavClient {
    CalDavClient::new(Credentials::Basic {
        username: "alice".into(),
        password: "secret".into(),
    })
    .unwrap()
}

fn ics(uid: &str, summary: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20260105T090000Z\r\nSUMMARY:{summary}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

#[tokio::test]
async fn discovery_follows_well_known_redirect_keeping_propfind() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/.well-known/caldav"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", "/dav/"))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/"))
        .and(header("Depth", "0"))
        .and(header("Authorization", "Basic YWxpY2U6c2VjcmV0"))
        .and(body_string_contains("current-user-principal"))
        .respond_with(multistatus(&ok_prop(
            "/dav/",
            "<d:current-user-principal><d:href>/dav/principals/alice/</d:href></d:current-user-principal>",
        )))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/principals/alice/"))
        .and(body_string_contains("calendar-home-set"))
        .respond_with(multistatus(&ok_prop(
            "/dav/principals/alice/",
            "<c:calendar-home-set><d:href>/dav/calendars/alice</d:href></c:calendar-home-set>",
        )))
        .mount(&server)
        .await;

    let account = client()
        .discover(&Url::parse(&server.uri()).unwrap())
        .await
        .unwrap();
    assert_eq!(account.principal.path(), "/dav/principals/alice/");
    assert_eq!(account.calendar_homes.len(), 1);
    assert_eq!(account.calendar_homes[0].path(), "/dav/calendars/alice/");
}

#[tokio::test]
async fn discovery_reports_bad_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = client()
        .discover(&Url::parse(&server.uri()).unwrap())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Unauthorized), "{err:?}");
}

#[tokio::test]
async fn lists_calendars_with_properties() {
    let server = MockServer::start().await;
    let write = "<d:current-user-privilege-set><d:privilege><d:read/></d:privilege><d:privilege><d:write/></d:privilege></d:current-user-privilege-set>";
    let read = "<d:current-user-privilege-set><d:privilege><d:read/></d:privilege></d:current-user-privilege-set>";
    let body = [
        ok_prop("/cal/alice/", "<d:resourcetype><d:collection/></d:resourcetype>"),
        ok_prop(
            "/cal/alice/work/",
            &format!(
                r#"<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Work</d:displayname><ic:calendar-color>#3366FFFF</ic:calendar-color><ic:calendar-order>2</ic:calendar-order><cs:getctag>c1</cs:getctag><d:sync-token>http://x/sync/1</d:sync-token><c:supported-calendar-component-set><c:comp name="VEVENT"/></c:supported-calendar-component-set>{write}"#
            ),
        ),
        ok_prop(
            "/cal/alice/holidays/",
            &format!(
                r#"<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Holidays</d:displayname><ic:calendar-order>1</ic:calendar-order>{read}"#
            ),
        ),
        ok_prop(
            "/cal/alice/tasks/",
            &format!(
                r#"<d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Tasks</d:displayname><c:supported-calendar-component-set><c:comp name="VTODO"/></c:supported-calendar-component-set>{write}"#
            ),
        ),
        ok_prop(
            "/cal/alice/inbox/",
            "<d:resourcetype><d:collection/><c:schedule-inbox/></d:resourcetype>",
        ),
    ]
    .concat();
    Mock::given(method("PROPFIND"))
        .and(path("/cal/alice/"))
        .and(header("Depth", "1"))
        .respond_with(multistatus(&body))
        .mount(&server)
        .await;

    let home = Url::parse(&format!("{}/cal/alice/", server.uri())).unwrap();
    let cals = client().list_calendars(&home).await.unwrap();
    let names: Vec<String> = cals.iter().map(Calendar::name).collect();
    assert_eq!(names, ["Holidays", "Work", "Tasks"]);
    assert!(cals[0].read_only);
    let work = &cals[1];
    assert!(!work.read_only);
    assert_eq!(work.color.as_deref(), Some("#3366FFFF"));
    assert_eq!(work.ctag.as_deref(), Some("c1"));
    assert!(work.supports(ItemKind::Event) && !work.supports(ItemKind::Todo));
    assert!(cals[2].supports(ItemKind::Todo));
    assert!(
        cals[0].supports(ItemKind::Todo),
        "no component set means any"
    );
}

fn calendar(server: &MockServer, sync_token: Option<&str>, ctag: Option<&str>) -> Calendar {
    Calendar {
        href: Url::parse(&format!("{}/cal/work/", server.uri())).unwrap(),
        display_name: Some("Work".into()),
        description: None,
        color: None,
        order: None,
        components: vec![],
        ctag: ctag.map(Into::into),
        sync_token: sync_token.map(Into::into),
        read_only: false,
    }
}

fn href(server: &MockServer, name: &str) -> Url {
    Url::parse(&format!("{}/cal/work/{name}", server.uri())).unwrap()
}

#[tokio::test]
async fn incremental_sync_with_sync_collection() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(body_string_contains("<d:sync-token>tok-1</d:sync-token>"))
        .and(header("Depth", "0"))
        .respond_with(multistatus(&format!(
            "{}{}{}<d:response><d:href>/cal/work/b.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response><d:sync-token>tok-2</d:sync-token>",
            ok_prop("/cal/work/a.ics", "<d:getetag>\"a2\"</d:getetag>"),
            ok_prop("/cal/work/c.ics", "<d:getetag>\"c1\"</d:getetag>"),
            ok_prop("/cal/work/same.ics", "<d:getetag>\"s1\"</d:getetag>"),
        )))
        .mount(&server)
        .await;
    Mock::given(method("REPORT"))
        .and(body_string_contains("calendar-multiget"))
        .and(body_string_contains("/cal/work/a.ics"))
        .and(body_string_contains("/cal/work/c.ics"))
        .respond_with(multistatus(&format!(
            "{}{}",
            ok_prop(
                "/cal/work/a.ics",
                &format!("<d:getetag>\"a2\"</d:getetag><c:calendar-data>{}</c:calendar-data>", ics("a", "A")),
            ),
            ok_prop(
                "/cal/work/c.ics",
                &format!("<d:getetag>\"c1\"</d:getetag><c:calendar-data><![CDATA[{}]]></c:calendar-data>", ics("c", "C & D")),
            ),
        )))
        .expect(1)
        .mount(&server)
        .await;

    let state = SyncState {
        sync_token: Some("tok-1".into()),
        ctag: None,
        etags: HashMap::from([
            (href(&server, "a.ics"), "\"a1\"".into()),
            (href(&server, "b.ics"), "\"b1\"".into()),
            (href(&server, "same.ics"), "\"s1\"".into()),
        ]),
    };
    let cal = calendar(&server, Some("tok-2"), None);
    let changes = client().sync(&cal, &state).await.unwrap();
    assert_eq!(changes.upserted.len(), 2);
    assert_eq!(changes.deleted, vec![href(&server, "b.ics")]);
    assert_eq!(changes.state.sync_token.as_deref(), Some("tok-2"));
    assert_eq!(changes.state.etags.len(), 3);
    assert_eq!(changes.state.etags[&href(&server, "a.ics")], "\"a2\"");
    let c = changes
        .upserted
        .iter()
        .find(|o| o.href.path().ends_with("c.ics"))
        .unwrap();
    assert_eq!(c.parse().unwrap().items[0].summary().unwrap(), "C & D");

    // Nothing changed: no requests at all.
    let again = client().sync(&cal, &changes.state).await.unwrap();
    assert!(again.is_empty());
}

#[tokio::test]
async fn expired_sync_token_falls_back_to_full_listing() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(body_string_contains("<d:sync-token>stale</d:sync-token>"))
        .respond_with(ResponseTemplate::new(403).set_body_string(
            r#"<?xml version="1.0"?><d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("REPORT"))
        .and(body_string_contains("<d:sync-token></d:sync-token>"))
        .respond_with(multistatus(&format!(
            "{}<d:sync-token>fresh</d:sync-token>",
            ok_prop("/cal/work/a.ics", "<d:getetag>\"a1\"</d:getetag>")
        )))
        .mount(&server)
        .await;

    let state = SyncState {
        sync_token: Some("stale".into()),
        ctag: None,
        etags: HashMap::from([
            (href(&server, "a.ics"), "\"a1\"".into()),
            (href(&server, "gone.ics"), "\"g\"".into()),
        ]),
    };
    let changes = client()
        .sync(&calendar(&server, Some("fresh"), None), &state)
        .await
        .unwrap();
    assert!(
        changes.upserted.is_empty(),
        "a.ics unchanged, not refetched"
    );
    assert_eq!(changes.deleted, vec![href(&server, "gone.ics")]);
    assert_eq!(changes.state.sync_token.as_deref(), Some("fresh"));
}

#[tokio::test]
async fn etag_sync_when_server_has_no_sync_tokens() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/cal/work/"))
        .and(header("Depth", "1"))
        .respond_with(multistatus(&format!(
            "{}{}",
            ok_prop(
                "/cal/work/",
                "<d:resourcetype><d:collection/><c:calendar/></d:resourcetype>"
            ),
            ok_prop(
                "/cal/work/new.ics",
                "<d:getetag>\"n1\"</d:getetag><d:resourcetype/>"
            ),
        )))
        .mount(&server)
        .await;
    Mock::given(method("REPORT"))
        .and(body_string_contains("calendar-multiget"))
        .respond_with(multistatus(&ok_prop(
            "/cal/work/new.ics",
            &format!(
                "<d:getetag>\"n1\"</d:getetag><c:calendar-data>{}</c:calendar-data>",
                ics("n", "New")
            ),
        )))
        .mount(&server)
        .await;
    let state = SyncState {
        ctag: Some("old".into()),
        etags: HashMap::from([(href(&server, "old.ics"), "\"o\"".into())]),
        ..Default::default()
    };
    let changes = client()
        .sync(&calendar(&server, None, Some("new")), &state)
        .await
        .unwrap();
    assert_eq!(changes.upserted.len(), 1);
    assert_eq!(changes.deleted, vec![href(&server, "old.ics")]);
    assert_eq!(changes.state.ctag.as_deref(), Some("new"));
}

#[tokio::test]
async fn writes_are_conditional() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(header("If-None-Match", "*"))
        .and(header("Content-Type", "text/calendar; charset=utf-8"))
        .respond_with(ResponseTemplate::new(201).insert_header("ETag", "\"v1\""))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(header("If-Match", "\"v1\""))
        .respond_with(ResponseTemplate::new(204).insert_header("ETag", "\"v2\""))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(header("If-Match", "\"outdated\""))
        .respond_with(ResponseTemplate::new(412))
        .mount(&server)
        .await;

    let c = client();
    let cal = calendar(&server, None, None).href;
    let dt = |s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    let mut ev = Item::new_event(
        "Weekly",
        IcalTime::zoned(dt("2026-01-05 09:00"), Tz::Europe__Berlin),
        IcalTime::zoned(dt("2026-01-05 10:00"), Tz::Europe__Berlin),
    );
    ev.set_rrule(Some(&RecurRule::new("WEEKLY")));
    let mut obj = CalendarObject::new(ev);
    obj.sync_timezones();
    let created = c.create_object(&cal, &obj).await.unwrap();
    assert_eq!(created.etag.as_deref(), Some("\"v1\""));
    assert!(
        created
            .href
            .path()
            .ends_with(&format!("{}.ics", obj.uid().unwrap()))
    );

    let err = c
        .update_object(&created.href, Some("\"outdated\""), &obj)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::PreconditionFailed(_)), "{err:?}");

    // Split the series: original updated with If-Match, new half created.
    let outcome = obj
        .edit(
            Some(&IcalTime::zoned(dt("2026-02-02 09:00"), Tz::Europe__Berlin)),
            EditScope::ThisAndFollowing,
            Tz::Europe__Berlin,
            |it| it.set_summary(Some("Weekly (new time)")),
        )
        .unwrap();
    let applied = c
        .apply_edit(&cal, &created.href, created.etag.as_deref(), &outcome)
        .await
        .unwrap();
    assert_eq!(applied.updated_etag.as_deref(), Some("\"v2\""));
    assert!(applied.created.is_some());

    let received = server.received_requests().await.unwrap();
    let first_put = String::from_utf8(received[0].body.clone()).unwrap();
    assert!(first_put.contains("BEGIN:VTIMEZONE"));
    assert!(first_put.contains("RRULE:FREQ=WEEKLY"));
}

/// Nothing listening is a network error, not "no CalDAV here".
#[tokio::test]
async fn discover_reports_an_unreachable_server() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", free.local_addr().unwrap())).unwrap();
    drop(free);
    let client = CalDavClient::new(Credentials::None).unwrap();
    assert!(matches!(client.discover(&url).await, Err(Error::Http(_))));
}
