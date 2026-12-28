//! Calendars: what happens between two times, in Google Calendar and in the
//! Outlook calendar. A chat asks for a stretch of time (`read_calendar`), which a
//! search for words cannot answer; the two tools for every account work too, and
//! search a year back and ahead.
//!
//! Endpoints, parameters and fields are taken from the API references of the two
//! services; nothing here was tried against a live account.

use chrono::{DateTime, Days, Duration, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone};
use futures_util::future::join_all;
use reqwest::Method;
use serde_json::{json, Value};

use super::{facts, html_as_markdown, list, some, text, Api, Item, Reading};
use crate::connectors::ConnectorProvider;

const GOOGLE: &str = "https://www.googleapis.com";
const GRAPH: &str = "https://graph.microsoft.com";

/// The longest stretch one call may ask for.
const MAX_DAYS: i64 = 400;
/// How far a search looks back and ahead.
const SEARCH_DAYS: i64 = 365;
/// How many events of one Google calendar a search may find.
const FOUND_IN_GOOGLE: &str = "1000";
/// How many events of one Outlook calendar are looked through for words.
const LOOKED_THROUGH: &str = "500";
/// How many calendars of one account are read.
const MAX_CALENDARS: usize = 30;
/// How many people an event names in a list.
const NAMED_PEOPLE: usize = 12;

/// What a search shows of an event. It may find many, and people and texts would
/// make that answer too long.
const GOOGLE_FOUND: &str =
    "id,iCalUID,recurringEventId,summary,visibility,start,end,htmlLink,updated";
const GOOGLE_EVENT: &str = "id,iCalUID,recurringEventId,status,summary,location,start,end,attendees(displayName,email,self,resource,responseStatus),organizer(displayName,email,self),transparency,visibility,eventType,hangoutLink,conferenceData/entryPoints(entryPointType,uri),htmlLink,updated";
const OUTLOOK_EVENT: &str = "id,iCalUId,seriesMasterId,type,subject,bodyPreview,start,end,isAllDay,isCancelled,isOrganizer,location,attendees,organizer,responseStatus,showAs,sensitivity,onlineMeeting,webLink";

pub(super) fn is_calendar(provider: ConnectorProvider) -> bool {
    matches!(
        provider,
        ConnectorProvider::GoogleCalendar | ConnectorProvider::OutlookCalendar
    )
}

// --- time --------------------------------------------------------------------

/// `naive` where `zone` is. An hour that the change to summer time skips counts
/// as the one after it.
fn in_zone<Z: TimeZone>(zone: &Z, naive: NaiveDateTime) -> Result<DateTime<Z>, String> {
    zone.from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            zone.from_local_datetime(&(naive + Duration::hours(1)))
                .earliest()
        })
        .ok_or_else(|| format!("There is no such time: {naive}"))
}

fn midnight<Z: TimeZone>(zone: &Z, day: NaiveDate) -> Result<DateTime<Z>, String> {
    in_zone(zone, day.and_time(chrono::NaiveTime::MIN))
}

/// A stretch of time, as a chat asks for it.
#[derive(Clone, Debug)]
pub struct Window<Z: TimeZone = Local> {
    from: DateTime<Z>,
    to: DateTime<Z>,
}

impl<Z: TimeZone> Window<Z>
where
    Z::Offset: std::fmt::Display,
{
    /// `from` and `to` are days or times. Without `from` it starts now, without
    /// `to` it lasts a week. A day given as `to` counts in full.
    pub(super) fn new(
        now: DateTime<Z>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Self, String> {
        let zone = now.timezone();
        let given = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let from = match given(from) {
            None => now,
            Some(raw) => match raw.parse::<NaiveDate>() {
                Ok(day) => midnight(&zone, day)?,
                Err(_) => a_time(&zone, &raw)?,
            },
        };
        let next_day = |day: NaiveDate| {
            let next = day.checked_add_days(Days::new(1)).ok_or("Too far ahead")?;
            midnight(&zone, next)
        };
        let to = match given(to) {
            None => next_day((from.clone() + Duration::days(6)).date_naive())?,
            Some(raw) => match raw.parse::<NaiveDate>() {
                Ok(day) => next_day(day)?,
                Err(_) => a_time(&zone, &raw)?,
            },
        };
        if to <= from {
            return Err("'to' has to be after 'from'".to_string());
        }
        if to.clone() - from.clone() > Duration::days(MAX_DAYS) {
            return Err(format!(
                "That is too long a time. Ask for at most {MAX_DAYS} days"
            ));
        }
        Ok(Self { from, to })
    }

    /// Around now, for a search.
    fn around(now: &DateTime<Z>) -> Self {
        Self {
            from: now.clone() - Duration::days(SEARCH_DAYS),
            to: now.clone() + Duration::days(SEARCH_DAYS),
        }
    }

    /// For the question to the person: "Mon 28 Dec 2026 to Sun 3 Jan 2027".
    pub(super) fn in_words(&self) -> String {
        let first = self.from.date_naive();
        let last = (self.to.clone() - Duration::seconds(1)).date_naive();
        let day = |day: NaiveDate| day.format("%a %-d %b %Y").to_string();
        if first == last {
            day(first)
        } else {
            format!("{} to {}", day(first), day(last))
        }
    }

    /// For the answer to a chat, which has to know what day it is.
    pub(super) fn described(&self) -> Value {
        let now = chrono::Utc::now().with_timezone(&self.from.timezone());
        json!({
            "now": stamp(&now),
            "today": now.format("%A").to_string(),
            "from": stamp(&self.from),
            "to": stamp(&self.to),
        })
    }

    fn holds(&self, event: &Event<Z>) -> bool {
        let zone = self.from.timezone();
        let (Ok(start), Ok(end)) = (event.start.begins(&zone), event.end.ends(&zone)) else {
            return true;
        };
        // An event without a length belongs to the moment it starts.
        start < self.to && (end > self.from || (end == start && start == self.from))
    }
}

fn stamp<Z: TimeZone>(time: &DateTime<Z>) -> String
where
    Z::Offset: std::fmt::Display,
{
    time.to_rfc3339_opts(SecondsFormat::Secs, false)
}

/// A time with or without its distance to UTC; without, it is this computer's.
fn a_time<Z: TimeZone>(zone: &Z, raw: &str) -> Result<DateTime<Z>, String> {
    if let Ok(time) = DateTime::parse_from_rfc3339(raw) {
        return Ok(time.with_timezone(zone));
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(raw, format).ok())
        .ok_or_else(|| {
            format!(
                "'{}' is neither a day such as 2026-12-28 nor a time such as 2026-12-28T14:00",
                raw.chars().take(40).collect::<String>().escape_debug()
            )
        })
        .and_then(|naive| in_zone(zone, naive))
}

/// When an event starts or ends.
#[derive(Clone, Debug)]
enum When<Z: TimeZone> {
    /// An event for whole days. As the end it is the last of them.
    Day(NaiveDate),
    Time(DateTime<Z>),
}

impl<Z: TimeZone> When<Z>
where
    Z::Offset: std::fmt::Display,
{
    fn begins(&self, zone: &Z) -> Result<DateTime<Z>, String> {
        match self {
            Self::Day(day) => midnight(zone, *day),
            Self::Time(time) => Ok(time.clone()),
        }
    }

    fn ends(&self, zone: &Z) -> Result<DateTime<Z>, String> {
        match self {
            Self::Day(day) => midnight(zone, day.succ_opt().unwrap_or(*day)),
            Self::Time(time) => Ok(time.clone()),
        }
    }

    fn day(&self) -> NaiveDate {
        match self {
            Self::Day(day) => *day,
            Self::Time(time) => time.date_naive(),
        }
    }

    fn written(&self) -> String {
        match self {
            Self::Day(day) => day.to_string(),
            Self::Time(time) => stamp(time),
        }
    }

    fn in_words(&self) -> String {
        match self {
            Self::Day(day) => day.format("%a %-d %b %Y").to_string(),
            Self::Time(time) => time.format("%a %-d %b %Y, %H:%M").to_string(),
        }
    }
}

// --- an event ----------------------------------------------------------------

/// Someone who is invited.
#[derive(Clone, Debug, PartialEq)]
struct Person {
    name: String,
    answer: &'static str,
}

impl Person {
    fn in_words(&self) -> String {
        if self.answer.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.answer)
        }
    }
}

#[derive(Clone, Debug)]
struct Event<Z: TimeZone> {
    /// The calendar's id and the event's, divided by a slash.
    id: String,
    /// The same meeting in several calendars has the same one.
    uid: String,
    /// The recurring event this is one of.
    series: String,
    title: String,
    start: When<Z>,
    end: When<Z>,
    calendar: String,
    place: String,
    join: String,
    organizer: String,
    people: Vec<Person>,
    my_answer: &'static str,
    free: bool,
    cancelled: bool,
    repeats: bool,
    url: String,
    updated: String,
    about: String,
}

impl<Z: TimeZone> Event<Z>
where
    Z::Offset: std::fmt::Display,
{
    fn in_words(&self) -> String {
        match (&self.start, &self.end) {
            (When::Day(first), When::Day(last)) if first == last => {
                format!("{}, all day", self.start.in_words())
            }
            (When::Time(start), When::Time(end)) if start.date_naive() == end.date_naive() => {
                format!("{}–{}", self.start.in_words(), end.format("%H:%M"))
            }
            _ => format!("{} to {}", self.start.in_words(), self.end.in_words()),
        }
    }

    /// For the list a chat gets: what is empty is left out.
    fn listed(&self) -> Value {
        let mut event = json!({
            "id": self.id,
            "title": self.title,
            // Models are bad at telling a weekday from a date.
            "day": self.start.day().format("%A").to_string(),
            "start": self.start.written(),
            "end": self.end.written(),
            "calendar": self.calendar,
        });
        if matches!(self.start, When::Day(_)) {
            event["all_day"] = true.into();
        }
        let texts = [
            ("place", self.place.as_str()),
            ("join", &self.join),
            ("organizer", &self.organizer),
            ("my_answer", self.my_answer),
            ("url", &self.url),
        ];
        for (name, value) in texts {
            if !value.is_empty() {
                event[name] = value.into();
            }
        }
        if self.free {
            event["counts_as_free"] = true.into();
        }
        if self.cancelled {
            event["cancelled"] = true.into();
        }
        if !self.people.is_empty() {
            event["people"] = named(&self.people, NAMED_PEOPLE).into();
        }
        event
    }

    fn holds_words(&self, query: &str) -> bool {
        let people: Vec<_> = self.people.iter().map(|person| &*person.name).collect();
        let all = [
            &self.title,
            &self.place,
            &self.organizer,
            &self.about,
            &people.join(" "),
        ]
        .map(|text| text.to_lowercase())
        .join(" ");
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| all.contains(word))
    }

    fn found(&self) -> Item {
        Item {
            id: self.id.clone(),
            // Outlook gives the recurring event itself, not the next of it.
            title: if self.series.is_empty() && self.repeats {
                format!("{} (recurring since {})", self.title, self.start.in_words())
            } else {
                format!("{} ({})", self.title, self.in_words())
            },
            kind: if self.repeats {
                "recurring event"
            } else {
                "event"
            }
            .to_string(),
            url: self.url.clone(),
            updated_at: some(self.updated.clone()),
            excerpt: None,
        }
    }

    fn reading(&self, about: String) -> Reading {
        let people = named(&self.people, usize::MAX).join(", ");
        let mut text = facts(&[
            ("When", self.in_words()),
            ("Calendar", self.calendar.clone()),
            ("Place", self.place.clone()),
            ("Join", self.join.clone()),
            ("Organizer", self.organizer.clone()),
            ("People", people),
            ("My answer", self.my_answer.to_string()),
        ]);
        if self.cancelled {
            text.push_str("This event is cancelled.\n");
        }
        if !about.is_empty() {
            text = format!("{text}\n{about}\n");
        }
        Reading {
            title: self.title.clone(),
            url: self.url.clone(),
            updated_at: some(self.updated.clone()),
            text,
        }
    }
}

fn named(people: &[Person], most: usize) -> Vec<String> {
    let mut names: Vec<_> = people.iter().take(most).map(Person::in_words).collect();
    if people.len() > most {
        names.push(format!("and {} more", people.len() - most));
    }
    names
}

fn title_or(title: String, private: bool) -> String {
    match (title.is_empty(), private) {
        (false, _) => title,
        (true, true) => "Private event".to_string(),
        (true, false) => "Event without a title".to_string(),
    }
}

/// Two parts divided by a slash. Google's calendars are named like mail
/// addresses, some with a `#`, so more is allowed than in other ids; each part is
/// escaped on its way into the address.
fn place_of(id: &str) -> Result<(&str, &str), String> {
    let fine = |part: &str| {
        !part.is_empty()
            && part.len() <= 1024
            && !matches!(part, "." | "..")
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_!.:@#=+".contains(c))
    };
    id.split_once('/')
        .filter(|(calendar, event)| fine(calendar) && fine(event))
        .ok_or_else(|| {
            format!(
                "'{}' is not the id of an event",
                id.chars().take(60).collect::<String>().escape_debug()
            )
        })
}

// --- Google ------------------------------------------------------------------

/// The calendars a person sees in Google Calendar, their own first.
async fn google_calendars(api: &Api) -> Result<Vec<(String, String)>, String> {
    let answer = api
        .get(api.url(
            GOOGLE,
            &["calendar", "v3", "users", "me", "calendarList"],
            &[
                ("minAccessRole", "reader"),
                ("maxResults", "250"),
                (
                    "fields",
                    "items(id,summary,summaryOverride,selected,primary)",
                ),
            ],
        )?)
        .await?;
    let is = |calendar: &Value, name: &str| calendar[name].as_bool() == Some(true);
    let mut shown: Vec<_> = list(&answer, "/items")
        .iter()
        .filter(|calendar| is(calendar, "selected") || is(calendar, "primary"))
        .collect();
    shown.sort_by_key(|calendar| !is(calendar, "primary"));
    Ok(shown
        .into_iter()
        .take(MAX_CALENDARS)
        .map(|calendar| {
            let own = text(calendar, "/summaryOverride");
            let name = some(own).unwrap_or_else(|| text(calendar, "/summary"));
            (text(calendar, "/id"), name)
        })
        .collect())
}

fn google_when<Z: TimeZone>(value: &Value, zone: &Z, end: bool) -> Option<When<Z>> {
    if let Ok(time) = DateTime::parse_from_rfc3339(&text(value, "/dateTime")) {
        return Some(When::Time(time.with_timezone(zone)));
    }
    let day: NaiveDate = text(value, "/date").parse().ok()?;
    // Google names the day after the last one.
    Some(When::Day(if end { day.pred_opt()? } else { day }))
}

fn google_event<Z: TimeZone>(
    event: &Value,
    calendar: &(String, String),
    zone: &Z,
) -> Option<Event<Z>>
where
    Z::Offset: std::fmt::Display,
{
    let (calendar_id, calendar) = calendar;
    let name = |person: &Value| {
        some(text(person, "/displayName")).unwrap_or_else(|| text(person, "/email"))
    };
    let answer = |person: &Value| match person["responseStatus"].as_str() {
        Some("accepted") => "accepted",
        Some("declined") => "declined",
        Some("tentative") => "maybe",
        Some("needsAction") => "no answer yet",
        _ => "",
    };
    let is_self = |person: &Value| person["self"].as_bool() == Some(true);
    let invited = list(event, "/attendees");
    let start = google_when(&event["start"], zone, false)?;
    let end = match google_when(&event["end"], zone, true) {
        Some(end) if end.day() >= start.day() => end,
        _ => start.clone(),
    };
    let video = list(event, "/conferenceData/entryPoints")
        .iter()
        .find(|entry| entry["entryPointType"] == "video")
        .map(|entry| text(entry, "/uri"));
    Some(Event {
        id: format!("{calendar_id}/{}", text(event, "/id")),
        uid: text(event, "/iCalUID"),
        series: text(event, "/recurringEventId"),
        title: title_or(
            text(event, "/summary"),
            matches!(
                event["visibility"].as_str(),
                Some("private" | "confidential")
            ),
        ),
        start,
        end,
        calendar: calendar.clone(),
        place: text(event, "/location"),
        join: video.unwrap_or_else(|| text(event, "/hangoutLink")),
        organizer: if is_self(&event["organizer"]) {
            String::new()
        } else {
            name(&event["organizer"])
        },
        people: invited
            .iter()
            // A room is where it is, not who comes.
            .filter(|person| !is_self(person) && person["resource"].as_bool() != Some(true))
            .map(|person| Person {
                name: name(person),
                answer: answer(person),
            })
            .collect(),
        my_answer: invited
            .iter()
            .find(|person| is_self(person))
            .map_or("", answer),
        free: event["transparency"] == "transparent" || event["eventType"] == "workingLocation",
        cancelled: event["status"] == "cancelled",
        repeats: event.get("recurringEventId").is_some(),
        url: text(event, "/htmlLink"),
        updated: text(event, "/updated"),
        about: text(event, "/description"),
    })
}

async fn google_events<Z: TimeZone>(
    api: &Api,
    window: &Window<Z>,
    query: &str,
    most: &str,
    event_fields: &str,
) -> Result<Events<Z>, String>
where
    Z::Offset: std::fmt::Display,
{
    let calendars = google_calendars(api).await?;
    let (from, to) = (stamp(&window.from), stamp(&window.to));
    let fields = format!("nextPageToken,items({event_fields})");
    let zone = window.from.timezone();
    let answers = join_all(calendars.iter().map(|calendar| async {
        let mut parameters = vec![
            ("timeMin", from.as_str()),
            ("timeMax", &to),
            ("singleEvents", "true"),
            ("orderBy", "startTime"),
            ("maxResults", most),
            // With more guests than this, Google names none but the person.
            ("maxAttendees", "50"),
            ("fields", &fields),
        ];
        if !query.is_empty() {
            parameters.push(("q", query));
        }
        let path = ["calendar", "v3", "calendars", &calendar.0, "events"];
        let answer = api.get(api.url(GOOGLE, &path, &parameters)?).await?;
        let events: Vec<_> = list(&answer, "/items")
            .iter()
            .filter_map(|event| google_event(event, calendar, &zone))
            .collect();
        Ok((events, answer.get("nextPageToken").is_some()))
    }))
    .await;
    all_calendars(answers)
}

// --- Outlook -----------------------------------------------------------------

/// Stands for the calendar of an event that a search found, which does not say in
/// which one it is.
const MAILBOX: &str = "me";

async fn outlook_calendars(api: &Api) -> Result<Vec<(String, String)>, String> {
    let answer = api
        .get(api.url(
            GRAPH,
            &["v1.0", "me", "calendars"],
            &[("$top", "100"), ("$select", "id,name,isDefaultCalendar")],
        )?)
        .await?;
    let mut calendars: Vec<_> = list(&answer, "/value").iter().collect();
    calendars.sort_by_key(|calendar| calendar["isDefaultCalendar"].as_bool() != Some(true));
    Ok(calendars
        .into_iter()
        .take(MAX_CALENDARS)
        .map(|calendar| (text(calendar, "/id"), text(calendar, "/name")))
        .collect())
}

/// Outlook gives times in UTC, without saying so in the time itself.
fn outlook_time<Z: TimeZone>(value: &Value, zone: &Z) -> Option<DateTime<Z>> {
    let naive =
        NaiveDateTime::parse_from_str(&text(value, "/dateTime"), "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    Some(naive.and_utc().with_timezone(zone))
}

fn outlook_event<Z: TimeZone>(
    event: &Value,
    calendar: &(String, String),
    zone: &Z,
) -> Option<Event<Z>> {
    let (calendar_id, calendar) = calendar;
    let is = |name: &str| event[name].as_bool() == Some(true);
    let (start, end) = if is("isAllDay") {
        // Whole days have no place on the clock: midnight is that of the day
        // itself, and the end is the midnight after the last one.
        let day = |name: &str| {
            text(&event[name], "/dateTime")
                .get(..10)
                .and_then(|day| day.parse::<NaiveDate>().ok())
        };
        let start = day("start")?;
        let end = day("end").and_then(|end| end.pred_opt()).unwrap_or(start);
        (When::Day(start), When::Day(end.max(start)))
    } else {
        let start = outlook_time(&event["start"], zone)?;
        let end = outlook_time(&event["end"], zone).unwrap_or_else(|| start.clone());
        (When::Time(start), When::Time(end))
    };
    let name = |person: &Value| {
        some(text(person, "/emailAddress/name"))
            .unwrap_or_else(|| text(person, "/emailAddress/address"))
    };
    let answer = |status: &Value| match status["response"].as_str() {
        Some("accepted") => "accepted",
        Some("declined") => "declined",
        Some("tentativelyAccepted") => "maybe",
        Some("notResponded" | "none") => "no answer yet",
        _ => "",
    };
    let people: Vec<_> = list(event, "/attendees")
        .iter()
        .filter(|person| person["type"] != "resource")
        .map(|person| Person {
            name: name(person),
            answer: answer(&person["status"]),
        })
        .collect();
    let link = text(event, "/onlineMeeting/joinUrl");
    Some(Event {
        id: format!("{calendar_id}/{}", text(event, "/id")),
        uid: text(event, "/iCalUId"),
        series: text(event, "/seriesMasterId"),
        title: title_or(
            text(event, "/subject"),
            matches!(
                event["sensitivity"].as_str(),
                Some("private" | "confidential")
            ),
        ),
        start,
        end,
        calendar: calendar.clone(),
        place: text(event, "/location/displayName"),
        join: link,
        organizer: if is("isOrganizer") {
            String::new()
        } else {
            name(&event["organizer"])
        },
        // Nobody answers an event of their own without guests.
        my_answer: if people.is_empty() || is("isOrganizer") {
            ""
        } else {
            answer(&event["responseStatus"])
        },
        people,
        free: event["showAs"] == "free",
        cancelled: is("isCancelled"),
        repeats: matches!(
            event["type"].as_str(),
            Some("occurrence" | "exception" | "seriesMaster")
        ),
        url: text(event, "/webLink"),
        updated: text(event, "/lastModifiedDateTime"),
        about: text(event, "/bodyPreview"),
    })
}

async fn outlook_events<Z: TimeZone>(
    api: &Api,
    window: &Window<Z>,
    query: &str,
    most: &str,
) -> Result<Events<Z>, String>
where
    Z::Offset: std::fmt::Display,
{
    let calendars = outlook_calendars(api).await?;
    let (from, to) = (stamp(&window.from), stamp(&window.to));
    let zone = window.from.timezone();
    let answers = join_all(calendars.iter().map(|calendar| async {
        let path = ["v1.0", "me", "calendars", &calendar.0, "calendarView"];
        let parameters = [
            ("startDateTime", from.as_str()),
            ("endDateTime", &to),
            ("$orderby", "start/dateTime"),
            ("$select", OUTLOOK_EVENT),
            // Outlook cannot look for words in a stretch of time, so that
            // happens here, over more events than are wanted in the end.
            (
                "$top",
                if query.is_empty() {
                    most
                } else {
                    LOOKED_THROUGH
                },
            ),
        ];
        let answer = api.get(api.url(GRAPH, &path, &parameters)?).await?;
        let events: Vec<_> = list(&answer, "/value")
            .iter()
            .filter_map(|event| outlook_event(event, calendar, &zone))
            .filter(|event| query.is_empty() || event.holds_words(query))
            .collect();
        Ok((events, answer.get("@odata.nextLink").is_some()))
    }))
    .await;
    all_calendars(answers)
}

/// The events with `query` in the title. A recurring one is there once, with the
/// date it began.
async fn outlook_events_called<Z: TimeZone>(
    api: &Api,
    zone: &Z,
    query: &str,
) -> Result<Vec<Event<Z>>, String> {
    let filter = format!("contains(subject,'{}')", query.replace('\'', "''"));
    let url = api.url(
        GRAPH,
        &["v1.0", "me", "events"],
        &[
            ("$filter", &filter),
            ("$select", OUTLOOK_EVENT),
            ("$top", "100"),
        ],
    )?;
    let calendar = (MAILBOX.to_string(), String::new());
    Ok(list(&api.get(url).await?, "/value")
        .iter()
        .filter_map(|event| outlook_event(event, &calendar, zone))
        .collect())
}

// --- both --------------------------------------------------------------------

/// Events, and whether there are more of them.
type Events<Z> = (Vec<Event<Z>>, bool);

/// One calendar that cannot be read, such as one that is no longer shared, does
/// not hide the others.
fn all_calendars<Z: TimeZone>(
    answers: Vec<Result<Events<Z>, String>>,
) -> Result<Events<Z>, String> {
    let mut events = Vec::new();
    let mut more = false;
    let mut error = None;
    let mut worked = answers.is_empty();
    for answer in answers {
        match answer {
            Ok((found, cut)) => {
                worked = true;
                more |= cut;
                events.extend(found);
            }
            Err(message) => error = error.or(Some(message)),
        }
    }
    match error {
        Some(error) if !worked => Err(error),
        _ => Ok((events, more)),
    }
}

async fn events<Z: TimeZone>(
    api: &Api,
    provider: ConnectorProvider,
    window: &Window<Z>,
    query: &str,
    most: &str,
) -> Result<Events<Z>, String>
where
    Z::Offset: std::fmt::Display,
{
    let (events, more) = match provider {
        ConnectorProvider::GoogleCalendar => {
            google_events(api, window, query, most, GOOGLE_EVENT).await?
        }
        _ => outlook_events(api, window, query, most).await?,
    };
    Ok((in_order(events, window), more))
}

/// Each once, and as a calendar shows them.
fn in_order<Z: TimeZone>(mut events: Vec<Event<Z>>, window: &Window<Z>) -> Vec<Event<Z>>
where
    Z::Offset: std::fmt::Display,
{
    // Both services count whole days from the midnight of another time zone.
    events.retain(|event| window.holds(event));
    // The same meeting in the calendars of two people. The person's own calendar
    // comes first, so its entry stays.
    let mut seen = std::collections::HashSet::new();
    events.retain(|event| {
        event.uid.is_empty() || seen.insert((event.uid.clone(), event.start.written()))
    });
    let zone = window.from.timezone();
    // Whole days before the times of the day.
    events.sort_by_cached_key(|event| {
        let start = event.start.begins(&zone).map(|start| start.timestamp());
        (
            start.unwrap_or_default(),
            matches!(event.start, When::Time(_)),
        )
    });
    events
}

/// What is in the window, and whether there is more than that.
pub(super) async fn agenda<Z: TimeZone>(
    api: &Api,
    provider: ConnectorProvider,
    window: &Window<Z>,
    query: &str,
    limit: usize,
) -> Result<(Vec<Value>, bool), String>
where
    Z::Offset: std::fmt::Display,
{
    let (events, more) = events(api, provider, window, query, &limit.to_string()).await?;
    let more = more || events.len() > limit;
    Ok((events.iter().take(limit).map(Event::listed).collect(), more))
}

/// The events with these words, those closest to now first, and of a recurring
/// one only that. Without words, what comes next.
pub(super) async fn search<Z: TimeZone>(
    api: &Api,
    provider: ConnectorProvider,
    now: DateTime<Z>,
    query: &str,
    limit: usize,
) -> Result<Vec<Item>, String>
where
    Z::Offset: std::fmt::Display,
{
    if query.is_empty() {
        let window = Window {
            to: now.clone() + Duration::days(SEARCH_DAYS),
            from: now,
        };
        let (events, _) = events(api, provider, &window, "", &limit.to_string()).await?;
        return Ok(events.iter().take(limit).map(Event::found).collect());
    }
    let mut events = if provider == ConnectorProvider::GoogleCalendar {
        let window = Window::around(&now);
        let found = google_events(api, &window, query, FOUND_IN_GOOGLE, GOOGLE_FOUND).await?;
        in_order(found.0, &window)
    } else {
        outlook_events_called(api, &now.timezone(), query).await?
    };
    let zone = now.timezone();
    events.sort_by_cached_key(|event| {
        let start = event.start.begins(&zone).unwrap_or_else(|_| now.clone());
        (start - now.clone()).num_seconds().abs()
    });
    let mut seen = std::collections::HashSet::new();
    events.retain(|event| event.series.is_empty() || seen.insert(event.series.clone()));
    Ok(events.iter().take(limit).map(Event::found).collect())
}

/// One event with everything it says.
pub(super) async fn read<Z: TimeZone>(
    api: &Api,
    provider: ConnectorProvider,
    zone: &Z,
    id: &str,
) -> Result<Reading, String>
where
    Z::Offset: std::fmt::Display,
{
    let (calendar, event) = place_of(id)?;
    let missing = || "The service did not say when this event is".to_string();
    if provider == ConnectorProvider::GoogleCalendar {
        let path = ["calendar", "v3", "calendars", calendar, "events", event];
        let fields = format!("{GOOGLE_EVENT},description");
        let answer = api
            .get(api.url(GOOGLE, &path, &[("fields", &fields)])?)
            .await?;
        // The calendar's name is not worth another request.
        let calendar = (calendar.to_string(), String::new());
        let event = google_event(&answer, &calendar, zone).ok_or_else(missing)?;
        let about = event.about.clone();
        // Written on the web it is HTML, written on a phone it is not.
        let about = if about.contains("</") || about.contains("<br") {
            html_as_markdown(&about)?
        } else {
            about
        };
        return Ok(event.reading(about));
    }
    let path = match calendar {
        MAILBOX => vec!["v1.0", "me", "events", event],
        _ => vec!["v1.0", "me", "calendars", calendar, "events", event],
    };
    let plain = [("prefer", "outlook.body-content-type=\"text\"".to_string())];
    let answer = api
        .call(Method::GET, api.url(GRAPH, &path, &[])?, &plain, None)
        .await?;
    let calendar = (calendar.to_string(), String::new());
    let event = outlook_event(&answer, &calendar, zone).ok_or_else(missing)?;
    let about = text(&answer, "/body/content");
    let about = if answer["body"]["contentType"] == "html" {
        html_as_markdown(&about)?
    } else {
        about
    };
    Ok(event.reading(about.trim().to_string()))
}

#[cfg(test)]
mod tests;
