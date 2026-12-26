use chrono::{FixedOffset, Utc};
use serde_json::json;

use super::super::stand_in::{Answer, Service};
use super::*;

/// One hour east of Greenwich, whatever this computer is set to.
fn zone() -> FixedOffset {
    FixedOffset::east_opt(3600).unwrap()
}

/// A Saturday.
fn now() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339("2026-12-26T10:15:00+01:00").unwrap()
}

fn window(from: &str, to: &str) -> Result<Window<FixedOffset>, String> {
    Window::new(now(), Some(from), Some(to))
}

#[test]
fn a_stretch_of_time_is_what_a_person_means_by_it() {
    let edges = |from, to| {
        let window = Window::new(now(), from, to).unwrap();
        (stamp(&window.from), stamp(&window.to))
    };
    let of = |from: &str, to: &str| (from.to_string(), to.to_string());
    // The next seven days, today included.
    assert_eq!(
        edges(None, None),
        of("2026-12-26T10:15:00+01:00", "2027-01-02T00:00:00+01:00")
    );
    assert_eq!(edges(Some(""), Some(" ")), edges(None, None));
    assert_eq!(
        edges(Some("2026-12-28"), Some("2026-12-28")),
        of("2026-12-28T00:00:00+01:00", "2026-12-29T00:00:00+01:00")
    );
    // A time without an offset is this computer's.
    assert_eq!(
        edges(Some("2026-12-28T14:00"), Some("2026-12-28T15:00:00Z")),
        of("2026-12-28T14:00:00+01:00", "2026-12-28T16:00:00+01:00")
    );

    assert!(window("tomorrow", "2026-12-28")
        .unwrap_err()
        .contains("such as 2026-12-28"));
    assert!(window("2026-12-28", "2026-12-27")
        .unwrap_err()
        .contains("after"));
    assert!(window("2026-01-01", "2027-12-31")
        .unwrap_err()
        .contains("too long"));
}

#[test]
fn the_question_names_the_days() {
    let asked = |from, to| window(from, to).unwrap().in_words();
    assert_eq!(asked("2026-12-28", "2026-12-28"), "Mon 28 Dec 2026");
    assert_eq!(
        asked("2026-12-28", "2027-01-03"),
        "Mon 28 Dec 2026 to Sun 3 Jan 2027"
    );
}

fn google() -> Service {
    Service::start(|request| {
        let calendar =
            |name: &str| format!("/www.googleapis.com/calendar/v3/calendars/{name}/events");
        let own = calendar("ada@example.com");
        if request.path == "/www.googleapis.com/calendar/v3/users/me/calendarList" {
            return Answer::Json(json!({ "items": [
                { "id": "team#1@group.calendar.google.com", "summary": "Team", "summaryOverride": "My team", "selected": true },
                { "id": "ada@example.com", "summary": "ada@example.com", "primary": true, "selected": true },
                { "id": "hidden@example.com", "summary": "Hidden" },
                { "id": "gone@example.com", "summary": "Gone", "selected": true },
            ] }));
        }
        let lunch = json!({ "id": "lunch1", "iCalUID": "lunch@google.com", "summary": "Lunch",
            "status": "confirmed", "location": "Café",
            "start": { "dateTime": "2026-12-28T11:00:00Z" }, "end": { "dateTime": "2026-12-28T12:00:00Z" },
            "organizer": { "displayName": "Bob", "email": "bob@example.com" },
            "attendees": [
                { "email": "ada@example.com", "self": true, "responseStatus": "needsAction" },
                { "email": "bob@example.com", "displayName": "Bob", "responseStatus": "accepted" },
                { "email": "room@resource.calendar.google.com", "resource": true, "responseStatus": "accepted" },
            ],
            "conferenceData": { "entryPoints": [
                { "entryPointType": "phone", "uri": "tel:+1" },
                { "entryPointType": "video", "uri": "https://meet.google.com/abc" },
            ] },
            "htmlLink": "https://calendar.google.com/lunch1", "updated": "2026-12-20T10:00:00Z" });
        if request.path == format!("{own}/lunch1") {
            let mut lunch = lunch;
            lunch["description"] = "Bring <b>cash</b><br>please".into();
            return Answer::Json(lunch);
        }
        if request.path == own {
            return Answer::Json(json!({ "items": [
                { "id": "sunday", "iCalUID": "s", "summary": "The day before",
                  "start": { "date": "2026-12-27" }, "end": { "date": "2026-12-28" } },
                { "id": "away", "iCalUID": "a", "summary": "Away", "transparency": "transparent",
                  "start": { "date": "2026-12-28" }, "end": { "date": "2026-12-30" } },
                { "id": "standup_1", "iCalUID": "u", "recurringEventId": "standup", "visibility": "private",
                  "start": { "dateTime": "2026-12-28T09:00:00+01:00" }, "end": { "dateTime": "2026-12-28T09:15:00+01:00" } },
                lunch,
            ] }));
        }
        if request
            .path
            .starts_with(&calendar("team%231@group.calendar.google.com"))
        {
            // Bob's lunch is in the team's calendar as well.
            return Answer::Json(json!({ "nextPageToken": "more", "items": [lunch] }));
        }
        Answer::Refused(403, "no longer shared")
    })
}

#[tokio::test]
async fn google_lists_the_days_of_every_calendar_that_is_shown() {
    let service = google();
    let reader = service.reader(ConnectorProvider::GoogleCalendar);
    let window = window("2026-12-28", "2026-12-28").unwrap();
    let (events, more) = agenda(&reader.api, reader.provider, &window, "", 50)
        .await
        .unwrap();
    // The day before ends when this one begins, and the lunch is in two calendars.
    let titles: Vec<_> = events.iter().map(|event| text(event, "/title")).collect();
    assert_eq!(titles, ["Away", "Private event", "Lunch"]);
    assert!(more);

    let away = &events[0];
    assert_eq!(away["all_day"], true);
    assert_eq!(away["start"], "2026-12-28");
    assert_eq!(away["end"], "2026-12-29", "the last day, not the one after");
    assert_eq!(away["counts_as_free"], true);
    assert_eq!(
        events[2],
        json!({
            "id": "ada@example.com/lunch1", "title": "Lunch", "day": "Monday",
            "start": "2026-12-28T12:00:00+01:00", "end": "2026-12-28T13:00:00+01:00",
            "calendar": "ada@example.com", "place": "Café", "join": "https://meet.google.com/abc",
            "organizer": "Bob", "people": ["Bob (accepted)"], "my_answer": "no answer yet",
            "url": "https://calendar.google.com/lunch1",
        })
    );

    let asked = service.seen("/calendars/ada@example.com/events");
    assert_eq!(asked.parameter("timeMin"), "2026-12-28T00:00:00+01:00");
    assert_eq!(asked.parameter("timeMax"), "2026-12-29T00:00:00+01:00");
    assert_eq!(asked.parameter("singleEvents"), "true");
    assert_eq!(asked.parameter("q"), "");
    let seen = service.seen.lock().unwrap();
    assert!(!seen.iter().any(|request| request.path.contains("hidden")));
    assert!(seen.iter().all(|request| request.line.starts_with("GET ")));
}

#[tokio::test]
async fn an_event_says_everything_when_it_is_read() {
    let service = google();
    let reader = service.reader(ConnectorProvider::GoogleCalendar);
    let id = "ada@example.com/lunch1";
    let reading = read(&reader.api, reader.provider, &zone(), id)
        .await
        .unwrap();
    assert_eq!(reading.title, "Lunch");
    for part in [
        "When: Mon 28 Dec 2026, 12:00–13:00\n",
        "Place: Café\n",
        "Join: https://meet.google.com/abc\n",
        "People: Bob (accepted)\n",
        "My answer: no answer yet\n",
        "Bring **cash**",
    ] {
        assert!(reading.text.contains(part), "{part}: {}", reading.text);
    }
    assert!(!reading.text.contains("<br>"));
}

#[tokio::test]
async fn a_search_finds_a_recurring_event_once_and_closest_to_now() {
    let service = Service::start(|request| {
        if request.path.ends_with("/calendarList") {
            return Answer::Json(
                json!({ "items": [{ "id": "me", "summary": "Me", "primary": true }] }),
            );
        }
        let standup = |id: &str, day: &str| {
            json!({ "id": id, "iCalUID": "u", "recurringEventId": "standup", "summary": "Standup",
                "start": { "date": day }, "end": { "date": day } })
        };
        Answer::Json(json!({ "items": [
            standup("old", "2026-12-07"),
            standup("last", "2026-12-24"),
            standup("next", "2026-12-28"),
            { "id": "x", "summary": "Standup party", "start": { "date": "2027-03-01" }, "end": { "date": "2027-03-02" } },
        ] }))
    });
    let reader = service.reader(ConnectorProvider::GoogleCalendar);
    let found = search(&reader.api, reader.provider, now(), "standup", 5)
        .await
        .unwrap();
    let titles: Vec<_> = found.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Standup (Mon 28 Dec 2026, all day)",
            "Standup party (Mon 1 Mar 2027, all day)"
        ]
    );
    assert_eq!(found[0].kind, "recurring event");
    assert_eq!(found[1].kind, "event");
    let asked = service.seen("/calendars/me/events");
    assert_eq!(asked.parameter("q"), "standup");
    // A search may find many, so it leaves the guests out.
    assert!(!asked.parameter("fields").contains("attendees"));

    // Without words it is what comes next.
    service.seen.lock().unwrap().clear();
    search(&reader.api, reader.provider, now(), "", 5)
        .await
        .unwrap();
    let asked = service.seen("/calendars/me/events");
    assert_eq!(asked.parameter("timeMin"), "2026-12-26T10:15:00+01:00");
    assert_eq!(asked.parameter("maxResults"), "5");
}

fn outlook() -> Service {
    Service::start(|request| {
        let review = json!({ "id": "AAMk_review=", "iCalUId": "r", "type": "singleInstance",
            "subject": "Review", "bodyPreview": "Numbers for Q3",
            "start": { "dateTime": "2026-12-28T13:00:00.0000000", "timeZone": "UTC" },
            "end": { "dateTime": "2026-12-28T14:30:00.0000000", "timeZone": "UTC" },
            "location": { "displayName": "Room 4" },
            "organizer": { "emailAddress": { "name": "Bob", "address": "bob@contoso.com" } },
            "attendees": [
                { "type": "required", "status": { "response": "none" }, "emailAddress": { "name": "Cleo", "address": "cleo@contoso.com" } },
                { "type": "resource", "status": { "response": "accepted" }, "emailAddress": { "name": "Room 4" } },
            ],
            "responseStatus": { "response": "tentativelyAccepted" }, "showAs": "tentative",
            "onlineMeeting": { "joinUrl": "https://teams.microsoft.com/x" },
            "webLink": "https://outlook.office365.com/review" });
        match request.path.as_str() {
            "/graph.microsoft.com/v1.0/me/calendars" => Answer::Json(json!({ "value": [
                { "id": "AAMk_team=", "name": "Team" },
                { "id": "AAMk_own=", "name": "Calendar", "isDefaultCalendar": true },
            ] })),
            "/graph.microsoft.com/v1.0/me/calendars/AAMk_own=/calendarView" => {
                Answer::Json(json!({ "value": [
                // Outlook counts whole days from midnight in UTC, one hour into ours.
                { "id": "1", "iCalUId": "1", "subject": "The day before", "isAllDay": true,
                  "start": { "dateTime": "2026-12-27T00:00:00.0000000" }, "end": { "dateTime": "2026-12-28T00:00:00.0000000" } },
                { "id": "2", "iCalUId": "2", "subject": "Fair", "isAllDay": true, "isOrganizer": true, "showAs": "free",
                  "start": { "dateTime": "2026-12-28T00:00:00.0000000" }, "end": { "dateTime": "2026-12-30T00:00:00.0000000" } },
                { "id": "3", "iCalUId": "3", "subject": "Dropped", "isCancelled": true, "type": "occurrence",
                  "start": { "dateTime": "2026-12-28T08:00:00.0000000" }, "end": { "dateTime": "2026-12-28T09:00:00.0000000" } },
                review,
            ] }))
            }
            "/graph.microsoft.com/v1.0/me/calendars/AAMk_team=/calendarView" => {
                Answer::Json(json!({ "value": [] }))
            }
            "/graph.microsoft.com/v1.0/me/events" => Answer::Json(json!({ "value": [
                { "id": "series=", "subject": "Bob's weekly", "type": "seriesMaster",
                  "start": { "dateTime": "2026-01-05T09:00:00.0000000" }, "end": { "dateTime": "2026-01-05T10:00:00.0000000" } },
            ] })),
            "/graph.microsoft.com/v1.0/me/events/AAMk_review="
            | "/graph.microsoft.com/v1.0/me/calendars/AAMk_own=/events/AAMk_review=" => {
                let mut review = review;
                review["body"] =
                    json!({ "contentType": "text", "content": "Numbers for Q3 and Q4\r\n" });
                Answer::Json(review)
            }
            _ => Answer::Refused(404, "none"),
        }
    })
}

#[tokio::test]
async fn outlook_lists_the_days_in_the_time_of_this_computer() {
    let service = outlook();
    let reader = service.reader(ConnectorProvider::OutlookCalendar);
    let window = window("2026-12-28", "2026-12-28").unwrap();
    let list = |query: &'static str| {
        let (api, window) = (&reader.api, &window);
        async move {
            agenda(api, ConnectorProvider::OutlookCalendar, window, query, 50)
                .await
                .unwrap()
        }
    };
    let (events, more) = list("").await;
    assert!(!more);
    let titles: Vec<_> = events.iter().map(|event| text(event, "/title")).collect();
    assert_eq!(titles, ["Fair", "Dropped", "Review"]);
    assert_eq!(events[0]["end"], "2026-12-29");
    assert_eq!(events[0]["counts_as_free"], true);
    assert_eq!(events[1]["cancelled"], true);
    assert_eq!(
        events[2],
        json!({
            "id": "AAMk_own=/AAMk_review=", "title": "Review", "day": "Monday",
            "start": "2026-12-28T14:00:00+01:00", "end": "2026-12-28T15:30:00+01:00",
            "calendar": "Calendar", "place": "Room 4", "join": "https://teams.microsoft.com/x",
            "organizer": "Bob", "people": ["Cleo (no answer yet)"], "my_answer": "maybe",
            "url": "https://outlook.office365.com/review",
        })
    );
    let asked = service.seen("/AAMk_own=/calendarView");
    assert_eq!(
        asked.parameter("startDateTime"),
        "2026-12-28T00:00:00+01:00"
    );
    assert_eq!(asked.parameter("$top"), "50");

    // Outlook has no words to look for in a stretch of time, so the app does it.
    service.seen.lock().unwrap().clear();
    let (events, _) = list("q3 cleo").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["title"], "Review");
    assert_eq!(service.seen("/calendarView").parameter("$top"), "500");
}

#[tokio::test]
async fn outlook_searches_titles_and_reads_an_event() {
    let service = outlook();
    let reader = service.reader(ConnectorProvider::OutlookCalendar);
    let found = search(&reader.api, reader.provider, now(), "Bob's", 5)
        .await
        .unwrap();
    assert_eq!(found[0].id, "me/series=");
    assert_eq!(
        found[0].title,
        "Bob's weekly (recurring since Mon 5 Jan 2026, 10:00)"
    );
    assert_eq!(
        service.seen("/me/events").parameter("$filter"),
        "contains(subject,'Bob''s')"
    );

    for id in ["me/AAMk_review=", "AAMk_own=/AAMk_review="] {
        let reading = read(&reader.api, reader.provider, &zone(), id)
            .await
            .unwrap();
        assert!(reading.text.ends_with("Numbers for Q3 and Q4\n"), "{id}");
        assert!(reading.text.contains("My answer: maybe"), "{id}");
    }
    let asked = service.seen("/me/events/AAMk_review=");
    assert!(asked
        .head
        .to_lowercase()
        .contains("prefer: outlook.body-content-type=\"text\""));
}

#[tokio::test]
async fn no_id_leaves_the_calendar() {
    let service = Service::start(|_| Answer::Json(json!({})));
    for provider in [
        ConnectorProvider::GoogleCalendar,
        ConnectorProvider::OutlookCalendar,
    ] {
        let api = service.reader(provider).api;
        for id in [
            "", "a", "a/", "/b", "../b", "a/..", "a/b/c", "a/b?x=1", "a%2F/b",
        ] {
            assert!(read(&api, provider, &Utc, id).await.is_err(), "{id}");
        }
    }
    assert!(service.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_account_whose_calendars_all_fail_is_an_error() {
    let service = Service::start(|request| {
        if request.path.ends_with("/calendarList") {
            Answer::Json(json!({ "items": [{ "id": "a", "selected": true }] }))
        } else {
            Answer::Refused(403, "Calendar API is disabled")
        }
    });
    let reader = service.reader(ConnectorProvider::GoogleCalendar);
    let window = window("2026-12-28", "2026-12-28").unwrap();
    let error = agenda(&reader.api, reader.provider, &window, "", 5)
        .await
        .unwrap_err();
    assert!(error.contains("Calendar API is disabled"), "{error}");
}

#[test]
fn a_long_list_of_people_is_cut() {
    let people: Vec<_> = (0..15)
        .map(|number| Person {
            name: format!("P{number}"),
            answer: "",
        })
        .collect();
    let names = named(&people, NAMED_PEOPLE);
    assert_eq!(names.len(), NAMED_PEOPLE + 1);
    assert_eq!(names.last().unwrap(), "and 3 more");
}
