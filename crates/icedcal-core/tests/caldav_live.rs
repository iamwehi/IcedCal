//! End-to-end test against a real CalDAV server.
//!
//! Skipped unless `ICEDCAL_TEST_CALDAV_URL` is set. `scripts/test-radicale.sh` starts
//! a throwaway Radicale server and runs this. Against another server, also set
//! `ICEDCAL_TEST_CALDAV_USER` / `ICEDCAL_TEST_CALDAV_PASSWORD`; the test creates and
//! deletes its own calendar and leaves the others alone.

use chrono::{Duration, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use icedcal_core::caldav::{CalDavClient, CalendarPatch, Credentials, NewCalendar, SyncState};
use icedcal_core::{CalendarObject, EditScope, IcalTime, Item, ItemKind, RecurRule};
use url::Url;

fn dt(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
}

#[tokio::test]
async fn full_round_trip() {
    let Ok(url) = std::env::var("ICEDCAL_TEST_CALDAV_URL") else {
        eprintln!("ICEDCAL_TEST_CALDAV_URL not set; skipping live CalDAV test");
        return;
    };
    let user = std::env::var("ICEDCAL_TEST_CALDAV_USER").unwrap_or_else(|_| "icedcal".into());
    let password =
        std::env::var("ICEDCAL_TEST_CALDAV_PASSWORD").unwrap_or_else(|_| "icedcal".into());
    let client = CalDavClient::new(Credentials::Basic {
        username: user,
        password,
    })
    .unwrap();
    let tz = Tz::Europe__Berlin;

    // Discovery and calendar management.
    let account = client.discover(&Url::parse(&url).unwrap()).await.unwrap();
    let home = &account.calendar_homes[0];
    let cal_url = client
        .create_calendar(
            home,
            &NewCalendar {
                display_name: "IcedCal test".into(),
                color: Some("#FF8800FF".into()),
                description: None,
                components: vec![ItemKind::Event, ItemKind::Todo],
            },
        )
        .await
        .unwrap();
    // Run the scenario in its own task so the calendar is deleted even if it panics.
    let outcome = tokio::spawn(scenario(client.clone(), home.clone(), cal_url.clone(), tz)).await;
    client.delete_calendar(&cal_url).await.unwrap();
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

async fn scenario(client: CalDavClient, home: Url, cal_url: Url, tz: Tz) {
    let home = &home;
    {
        client
            .update_calendar(
                &cal_url,
                &CalendarPatch {
                    display_name: Some("IcedCal test (renamed)".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let cals = client.list_calendars(home).await.unwrap();
        let cal = cals
            .iter()
            .find(|c| c.href.path() == cal_url.path())
            .expect("new calendar listed");
        assert_eq!(cal.display_name.as_deref(), Some("IcedCal test (renamed)"));
        assert_eq!(cal.color.as_deref(), Some("#FF8800FF"));

        // Create: a timed weekly series, an all-day event and a todo.
        let mut weekly = Item::new_event(
            "Weekly sync",
            IcalTime::zoned(dt("2026-03-02 09:00"), tz),
            IcalTime::zoned(dt("2026-03-02 09:30"), tz),
        );
        weekly.set_rrule(Some(&RecurRule::parse("FREQ=WEEKLY;COUNT=6")));
        let mut weekly = CalendarObject::new(weekly);
        weekly.sync_timezones();
        let weekly_remote = client.create_object(&cal.href, &weekly).await.unwrap();

        let holiday = CalendarObject::new(Item::new_all_day_event(
            "Holiday",
            NaiveDate::from_ymd_opt(2026, 3, 10).unwrap(),
            NaiveDate::from_ymd_opt(2026, 3, 12).unwrap(),
        ));
        client.create_object(&cal.href, &holiday).await.unwrap();

        let mut todo = Item::new_todo("File taxes");
        todo.set_due(Some(IcalTime::Date(
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
        )));
        client
            .create_object(&cal.href, &CalendarObject::new(todo))
            .await
            .unwrap();

        // Initial sync sees all three.
        let cal = client.get_calendar(&cal.href).await.unwrap();
        let first = client.sync(&cal, &SyncState::default()).await.unwrap();
        assert_eq!(first.upserted.len(), 3);

        // Time-range query: only March 9–13 (the holiday and one weekly occurrence).
        let from = IcalTime::zoned(dt("2026-03-09 00:00"), tz).to_utc(tz);
        let events = client
            .fetch_objects(
                &cal.href,
                Some(ItemKind::Event),
                Some((from, from + Duration::days(4))),
            )
            .await
            .unwrap();
        assert_eq!(events.len(), 2);
        let todos = client
            .fetch_objects(&cal.href, Some(ItemKind::Todo), None)
            .await
            .unwrap();
        assert_eq!(todos.len(), 1);

        // Move one occurrence, then rename the rest of the series from 23 March on.
        let fetched = client.get_object(&weekly_remote.href).await.unwrap();
        let obj = fetched.parse().unwrap();
        let outcome = obj
            .edit(
                Some(&IcalTime::zoned(dt("2026-03-09 09:00"), tz)),
                EditScope::ThisOccurrence,
                tz,
                |it| {
                    it.set_start(Some(IcalTime::zoned(dt("2026-03-09 14:00"), tz)));
                    it.set_end(Some(IcalTime::zoned(dt("2026-03-09 14:30"), tz)));
                },
            )
            .unwrap();
        let applied = client
            .apply_edit(&cal.href, &fetched.href, fetched.etag.as_deref(), &outcome)
            .await
            .unwrap();
        let fetched = client.get_object(&weekly_remote.href).await.unwrap();
        assert!(applied.updated_etag.is_none() || applied.updated_etag == fetched.etag);
        let obj = fetched.parse().unwrap();
        assert_eq!(obj.items.len(), 2, "override stored");
        let outcome = obj
            .edit(
                Some(&IcalTime::zoned(dt("2026-03-23 09:00"), tz)),
                EditScope::ThisAndFollowing,
                tz,
                |it| it.set_summary(Some("Weekly sync (new team)")),
            )
            .unwrap();
        let applied = client
            .apply_edit(&cal.href, &fetched.href, fetched.etag.as_deref(), &outcome)
            .await
            .unwrap();
        assert!(applied.created.is_some());

        // A stale ETag is refused.
        let stale = client
            .update_object(&fetched.href, fetched.etag.as_deref(), &obj)
            .await;
        assert!(matches!(
            stale,
            Err(icedcal_core::caldav::Error::PreconditionFailed(_))
        ));

        // Incremental sync picks up exactly the changes, and expansion shows them.
        let cal = client.get_calendar(&cal.href).await.unwrap();
        let second = client.sync(&cal, &first.state).await.unwrap();
        assert_eq!(second.upserted.len(), 2, "split original + new series");
        let mut titles = Vec::new();
        for o in &second.upserted {
            let obj = o.parse().unwrap();
            let start = IcalTime::zoned(dt("2026-03-01 00:00"), tz).to_utc(tz);
            for occ in obj
                .occurrences(start, start + Duration::days(60), tz)
                .unwrap()
            {
                let s = occ.start.as_ref().unwrap().naive_local();
                titles.push(format!(
                    "{} {}",
                    s.format("%m-%d %H:%M"),
                    obj.items[occ.item_index].summary().unwrap()
                ));
            }
        }
        titles.sort();
        assert_eq!(
            titles,
            [
                "03-02 09:00 Weekly sync",
                "03-09 14:00 Weekly sync",
                "03-16 09:00 Weekly sync",
                "03-23 09:00 Weekly sync (new team)",
                "03-30 09:00 Weekly sync (new team)",
                "04-06 09:00 Weekly sync (new team)",
            ]
        );

        // Delete one occurrence of the new series, then the todo.
        let new_series = applied.created.unwrap();
        let fetched = client.get_object(&new_series.href).await.unwrap();
        let outcome = fetched
            .parse()
            .unwrap()
            .delete(
                Some(&IcalTime::zoned(dt("2026-03-30 09:00"), tz)),
                EditScope::ThisOccurrence,
                tz,
            )
            .unwrap();
        client
            .apply_edit(&cal.href, &fetched.href, fetched.etag.as_deref(), &outcome)
            .await
            .unwrap();
        let todo = &todos[0];
        client
            .delete_object(&todo.href, todo.etag.as_deref())
            .await
            .unwrap();
        let cal = client.get_calendar(&cal.href).await.unwrap();
        let third = client.sync(&cal, &second.state).await.unwrap();
        assert_eq!(third.upserted.len(), 1);
        assert_eq!(third.deleted, vec![todo.href.clone()]);
    }
}
