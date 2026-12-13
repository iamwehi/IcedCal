//! The design's `handoff/test-vectors.json`, checked against this port: the UI's rule
//! mapping and the core's expansion, overlap layout, lane packing, ISO weeks and time
//! parsing.

use chrono::{NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use icedcal_core::EditScope;
use serde_json::Value;

use crate::dates::{iso_week, parse_time};
use crate::layout::{Span, layout_column, pack_lanes};
use crate::rules::{Freq, MonthMode, Rule};
use crate::store::{Calendar, Change, Store, new_object};
use crate::theme::CalColor;

const VECTORS: &str = include_str!("../tests/test-vectors.json");

fn vectors() -> Value {
    serde_json::from_str(VECTORS).unwrap()
}

fn date(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn datetime(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .unwrap_or_else(|_| date(s).and_hms_opt(0, 0, 0).unwrap())
}

fn rule_of(v: &Value) -> Option<Rule> {
    if v.is_null() {
        return None;
    }
    let freq = match v["freq"].as_str().unwrap() {
        "daily" => Freq::Daily,
        "weekly" => Freq::Weekly,
        "monthly" => Freq::Monthly,
        _ => Freq::Yearly,
    };
    Some(Rule {
        freq,
        interval: v["interval"].as_u64().unwrap_or(1) as u32,
        by_day: v["byDay"]
            .as_array()
            .map(|a| a.iter().map(|d| d.as_u64().unwrap() as usize).collect())
            .unwrap_or_default(),
        month_mode: if v["monthMode"] == "weekday" {
            MonthMode::Weekday
        } else {
            MonthMode::Date
        },
        count: v["count"].as_u64().map(|c| c as u32),
        until: v["until"].as_str().map(date),
    })
}

#[test]
fn expansion_through_the_store() {
    let tz: Tz = chrono_tz::Europe::Berlin;
    for case in vectors()["expansion"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let ev = &case["event"];
        let all_day = ev["allDay"].as_bool().unwrap();
        let (start, end) = (
            datetime(ev["start"].as_str().unwrap()),
            datetime(ev["end"].as_str().unwrap()),
        );
        let rule = rule_of(&ev["rrule"]);
        if let Some(r) = &rule {
            assert_eq!(r.describe(start.date()), case["summary"], "{name}: summary");
        }
        let obj = new_object("t", start, end, all_day, "", "", rule.as_ref(), tz);
        let cal = Calendar::local("c", "C", crate::colors::Tint::Named(CalColor::Green));
        let mut store = Store::in_memory(vec![cal], Vec::new());
        let id = store.add("c", obj);

        // Overrides and exclusions go through the same scoped edits the window uses.
        let wide = |s: &Store| store_instances(s, date("2020-01-01"), date("2035-01-01"), tz);
        for (key, patch) in ev["overrides"].as_object().unwrap() {
            let inst = wide(&store)
                .into_iter()
                .find(|i| i.rid.as_ref().unwrap().date() == date(key))
                .unwrap();
            let change = Change {
                title: patch["title"].as_str().map(String::from),
                ..Change::times(
                    datetime(patch["start"].as_str().unwrap()),
                    datetime(patch["end"].as_str().unwrap()),
                )
            };
            let entry = store.entry(&id).unwrap().obj.clone();
            let out = entry
                .edit(inst.rid.as_ref(), EditScope::ThisOccurrence, tz, |it| {
                    change.apply_to(it, tz)
                })
                .unwrap();
            store.apply(&id, out, None);
        }
        for key in ev["exdates"].as_array().unwrap() {
            let inst = wide(&store)
                .into_iter()
                .find(|i| i.rid.as_ref().unwrap().date() == date(key.as_str().unwrap()))
                .unwrap();
            let entry = store.entry(&id).unwrap().obj.clone();
            let out = entry
                .delete(inst.rid.as_ref(), EditScope::ThisOccurrence, tz)
                .unwrap();
            store.apply(&id, out, None);
        }

        let (from, to) = (
            date(case["range"]["from"].as_str().unwrap()),
            date(case["range"]["to"].as_str().unwrap()),
        );
        let got: Vec<String> = store_instances(&store, from, to, tz)
            .iter()
            .map(|i| {
                format!(
                    "{} {} {}",
                    i.start.format("%Y-%m-%dT%H:%M"),
                    i.end.format("%Y-%m-%dT%H:%M"),
                    i.title
                )
            })
            .collect();
        let want: Vec<String> = case["expect"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                format!(
                    "{} {} {}",
                    e["start"].as_str().unwrap(),
                    e["end"].as_str().unwrap(),
                    e["title"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

fn store_instances(
    s: &Store,
    from: NaiveDate,
    to: NaiveDate,
    tz: Tz,
) -> Vec<crate::store::Instance> {
    // All-day vectors write times as midnight; the store keeps them as dates.
    let mut v = s.instances(from, to, tz);
    v.sort_by_key(|i| i.start);
    v
}

#[test]
fn layout_column_matches() {
    let v = &vectors()["layoutColumn"];
    let items = v["items"].as_array().unwrap();
    let spans: Vec<Span> = items
        .iter()
        .map(|i| Span {
            s: i["s"].as_f64().unwrap() as f32,
            e: i["e"].as_f64().unwrap() as f32,
        })
        .collect();
    let out = layout_column(&spans, v["minLen"].as_f64().unwrap() as f32);
    for (i, it) in items.iter().enumerate() {
        let want = &v["expect"][it["id"].as_str().unwrap()];
        assert!(
            (out[i].left - want["left"].as_f64().unwrap() as f32).abs() < 1e-5,
            "{it}"
        );
        assert!(
            (out[i].width - want["width"].as_f64().unwrap() as f32).abs() < 1e-5,
            "{it}"
        );
    }
}

#[test]
fn pack_lanes_matches() {
    let v = &vectors()["packLanes"];
    let items = v["items"].as_array().unwrap();
    let bars: Vec<(usize, usize)> = items
        .iter()
        .map(|i| {
            (
                i["c0"].as_u64().unwrap() as usize,
                i["c1"].as_u64().unwrap() as usize,
            )
        })
        .collect();
    let (lanes, count) = pack_lanes(&bars);
    assert_eq!(count as u64, v["expect"]["count"].as_u64().unwrap());
    for (i, it) in items.iter().enumerate() {
        assert_eq!(
            lanes[i] as u64,
            v["expect"]["lane"][it["id"].as_str().unwrap()]
                .as_u64()
                .unwrap()
        );
    }
}

#[test]
fn iso_weeks_match() {
    for c in vectors()["isoWeek"].as_array().unwrap() {
        assert_eq!(
            iso_week(date(c["date"].as_str().unwrap())) as u64,
            c["week"].as_u64().unwrap(),
            "{c}"
        );
    }
}

#[test]
fn parse_time_matches() {
    for c in vectors()["parseTime"].as_array().unwrap() {
        assert_eq!(
            parse_time(c["text"].as_str().unwrap()),
            c["minutes"].as_i64(),
            "{c}"
        );
    }
}
