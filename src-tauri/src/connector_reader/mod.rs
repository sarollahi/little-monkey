//! Reads what a connected account can see: a search, and the text of one of
//! the things it found. Chats (`search_accounts`, `read_account_item`) and
//! knowledge sources both use it.
//!
//! The credential never leaves the backend. It is put into a header here, for
//! an address this module makes up itself — a service's own host, or the
//! instance recorded with the account — and nothing a model or a service says
//! can change that host. Every request goes through
//! [`crate::connectors::pinned_request`]: checked address, no private
//! networks, bounded size. A file that a service hands out from another host
//! (Microsoft and Box do) is fetched with one step to that host and without the
//! credential.
//!
//! It only reads. No call here changes anything in an account.

mod calendar;
mod services;
#[cfg(test)]
pub(crate) mod stand_in;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine as _;
use reqwest::Method;
use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::connectors::{
    self, ConnectorAccount, ConnectorProvider, PinnedAnswer, RequestBody, RequestLimits,
};

const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
const FILE_TIMEOUT: Duration = Duration::from_secs(120);

/// How many results one search may ask a service for.
pub const MAX_RESULTS: usize = 100;
/// What a chat gets per account when it does not say.
const CHAT_RESULTS: usize = 8;
const MAX_CHAT_RESULTS: usize = 25;
const DEFAULT_MAX_CHARS: usize = 20_000;
const MAX_CHARS: usize = 100_000;
/// How many events a chat gets when it does not say.
const CALENDAR_EVENTS: usize = 50;
const MAX_CALENDAR_EVENTS: usize = 200;

/// One thing a search found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    /// Names it for [`Reader::read`]. Only means something for the same account.
    pub id: String,
    pub title: String,
    pub kind: String,
    /// Where a person opens it.
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

/// The text of one thing, as Markdown.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub title: String,
    pub url: String,
    pub updated_at: Option<String>,
    pub text: String,
}

/// Whether an account can be read, for the settings and for what a chat is
/// offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Readable {
    Yes,
    /// It was connected before reading existed, so the service was never asked
    /// for the permission. Connecting it again asks.
    Reconnect,
    /// The service offers nothing to read.
    No,
}

/// The permissions that reading needs beyond the ones an account may have been
/// connected with. Any one that is missing means "connect again".
fn permissions_to_read(provider: ConnectorProvider) -> &'static [&'static str] {
    match provider {
        ConnectorProvider::GoogleDrive => &["auth/drive.readonly"],
        ConnectorProvider::MicrosoftGraph => &["Files.Read"],
        ConnectorProvider::GoogleCalendar => &["auth/calendar.readonly"],
        ConnectorProvider::OutlookCalendar => &["Calendars.Read"],
        ConnectorProvider::Asana => &["tasks:read"],
        ConnectorProvider::Dropbox => &["files.content.read"],
        ConnectorProvider::Airtable => &["data.records:read"],
        ConnectorProvider::Hubspot => &["crm.objects.contacts.read"],
        ConnectorProvider::Gitlab => &["read_api"],
        _ => &[],
    }
}

pub fn readable(account: &ConnectorAccount) -> Readable {
    match account.provider {
        // Discord gives a person's app no messages, only a bot; S3 and
        // extensions have knowledge sources of their own and nothing to search.
        ConnectorProvider::Discord | ConnectorProvider::S3 | ConnectorProvider::Extension => {
            Readable::No
        }
        provider => {
            // A provider that names no scopes gets the requested ones recorded
            // in one string, so this looks inside each.
            let granted =
                |wanted: &&str| account.scopes.iter().any(|scope| scope.contains(*wanted));
            if permissions_to_read(provider).iter().all(granted) {
                Readable::Yes
            } else {
                Readable::Reconnect
            }
        }
    }
}

fn service_name(provider: ConnectorProvider) -> &'static str {
    match provider {
        ConnectorProvider::Github => "GitHub",
        ConnectorProvider::Slack => "Slack",
        ConnectorProvider::Notion => "Notion",
        ConnectorProvider::Jira => "Jira",
        ConnectorProvider::S3 => "S3",
        ConnectorProvider::GoogleDrive => "Google Drive",
        ConnectorProvider::MicrosoftGraph => "OneDrive and SharePoint",
        ConnectorProvider::GoogleCalendar => "Google Calendar",
        ConnectorProvider::OutlookCalendar => "Outlook Calendar",
        ConnectorProvider::Linear => "Linear",
        ConnectorProvider::Asana => "Asana",
        ConnectorProvider::Dropbox => "Dropbox",
        ConnectorProvider::Box => "Box",
        ConnectorProvider::Airtable => "Airtable",
        ConnectorProvider::Zendesk => "Zendesk",
        ConnectorProvider::Hubspot => "HubSpot",
        ConnectorProvider::Discord => "Discord",
        ConnectorProvider::Gitlab => "GitLab",
        ConnectorProvider::Extension => "Extension",
    }
}

// --- requests ----------------------------------------------------------------

enum Credential {
    Bearer(String),
    Basic(String),
    /// GitHub: the `gh` program holds it and makes the requests.
    None,
}

/// What an adapter needs to talk to its service.
struct Api {
    credential: Credential,
    /// Where the service is, for the ones that differ per account: a GitLab,
    /// Zendesk or Jira address.
    origin: String,
    /// The account's own name at the service (HubSpot's links need it).
    identity: String,
    /// Tests only: a local server that plays every service. The host a request
    /// was meant for becomes the first part of its path.
    stand_in: Option<String>,
}

impl Api {
    async fn for_account(account: &ConnectorAccount) -> Result<Self, String> {
        let mut origin = String::new();
        let credential = match account.provider {
            ConnectorProvider::Github => Credential::None,
            ConnectorProvider::Slack | ConnectorProvider::Notion => {
                Credential::Bearer(connectors::read_credential(account)?)
            }
            ConnectorProvider::Jira => {
                let (site, email) = connectors::jira_connection(account)?;
                let site = Url::parse(&site).map_err(|e| format!("Invalid Jira site URL: {e}"))?;
                origin = connectors::origin_of(&site)?;
                let token = connectors::read_credential(account)?;
                Credential::Basic(
                    base64::engine::general_purpose::STANDARD.encode(format!("{email}:{token}")),
                )
            }
            provider => {
                if matches!(
                    provider,
                    ConnectorProvider::Gitlab | ConnectorProvider::Zendesk
                ) {
                    origin = crate::connector_oauth::instance_origin(account)?;
                }
                Credential::Bearer(crate::connector_oauth::access_token(account).await?)
            }
        };
        Ok(Self {
            credential,
            origin,
            identity: account.identity.clone().unwrap_or_default(),
            stand_in: None,
        })
    }

    /// `origin` + `path` + `query`. Every part of `path` is one part of the
    /// address, whatever it contains.
    fn url(&self, origin: &str, path: &[&str], query: &[(&str, &str)]) -> Result<Url, String> {
        let invalid = |e: url::ParseError| format!("Invalid address '{origin}': {e}");
        let mut url = Url::parse(origin).map_err(invalid)?;
        let mut host = None;
        if let Some(stand_in) = &self.stand_in {
            host = url.host_str().map(str::to_string);
            url = Url::parse(stand_in).map_err(invalid)?;
        }
        url.path_segments_mut()
            .map_err(|()| format!("Invalid address '{origin}'"))?
            .pop_if_empty()
            .extend(host.iter().map(String::as_str))
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    async fn send(
        &self,
        method: Method,
        url: &Url,
        headers: &[(&'static str, String)],
        body: Option<&Value>,
        with_credential: bool,
        limits: &RequestLimits,
    ) -> Result<PinnedAnswer, String> {
        let mut headers = headers.to_vec();
        match &self.credential {
            Credential::Bearer(token) if with_credential => {
                headers.push(("authorization", format!("Bearer {token}")));
            }
            Credential::Basic(encoded) if with_credential => {
                headers.push(("authorization", format!("Basic {encoded}")));
            }
            _ => {}
        }
        connectors::pinned_request(
            method,
            url,
            &connectors::origin_of(url)?,
            self.stand_in.is_some(),
            &headers,
            None,
            body.map_or(RequestBody::None, RequestBody::Json),
            limits,
        )
        .await
    }

    async fn call(
        &self,
        method: Method,
        url: Url,
        headers: &[(&'static str, String)],
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let limits = RequestLimits {
            what: "Account",
            timeout: ANSWER_TIMEOUT,
            max_bytes: MAX_ANSWER_BYTES,
        };
        let mut headers = headers.to_vec();
        headers.push(("accept", "application/json".to_string()));
        let answer = self
            .send(method, &url, &headers, body, true, &limits)
            .await?;
        if !answer.status.is_success() {
            return Err(refusal(&answer));
        }
        serde_json::from_slice(&answer.body)
            .map_err(|e| format!("The service sent an answer that is not JSON: {e}"))
    }

    async fn get(&self, url: Url) -> Result<Value, String> {
        self.call(Method::GET, url, &[], None).await
    }

    /// A file's bytes, following the one step to the host that keeps them.
    async fn file(
        &self,
        method: Method,
        url: Url,
        headers: &[(&'static str, String)],
    ) -> Result<Vec<u8>, String> {
        let limits = RequestLimits {
            what: "File",
            timeout: FILE_TIMEOUT,
            max_bytes: MAX_FILE_BYTES,
        };
        let mut answer = self
            .send(method, &url, headers, None, true, &limits)
            .await?;
        if answer.status.is_redirection() {
            let target = answer
                .location
                .as_deref()
                .and_then(|location| url.join(location).ok())
                .filter(|target| target.scheme() == "https" || self.stand_in.is_some())
                .ok_or("The service did not say where the file is")?;
            answer = self
                .send(Method::GET, &target, &[], None, false, &limits)
                .await?;
        }
        if answer.status == reqwest::StatusCode::ACCEPTED {
            return Err("The service is still preparing this file. Try again in a moment.".into());
        }
        if !answer.status.is_success() {
            return Err(refusal(&answer));
        }
        Ok(answer.body)
    }
}

/// A refused request, with what to do about it where that is known.
fn refusal(answer: &PinnedAnswer) -> String {
    let status = answer.status;
    let advice = match status.as_u16() {
        401 | 403 => {
            " (the account may lack the permission to read this; removing it and \
             connecting it again in Settings → Connectors asks for it)"
        }
        404 => " (it does not exist, or this account cannot see it)",
        429 => " (too many requests; wait a little)",
        _ => "",
    };
    format!(
        "The service answered HTTP {status}{advice}: {}",
        connectors::error_snippet(&answer.body)
    )
}

// --- helpers for the adapters ------------------------------------------------

/// The text or number at `pointer`, or an empty string.
fn text(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn list<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A part of an id that came back from a chat, before it becomes a part of an
/// address.
fn part(raw: &str) -> Result<&str, String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '!' | '.' | ':');
    if raw.is_empty() || raw.len() > 200 || matches!(raw, "." | "..") || !raw.chars().all(fine) {
        return Err(format!(
            "'{}' is not an id from search_accounts",
            raw.chars().take(60).collect::<String>().escape_debug()
        ));
    }
    Ok(raw)
}

/// `raw` as exactly `N` checked parts, divided by slashes.
fn parts<const N: usize>(raw: &str) -> Result<[&str; N], String> {
    let found = raw.split('/').map(part).collect::<Result<Vec<_>, _>>()?;
    found
        .try_into()
        .map_err(|_| format!("'{}' is not an id from search_accounts", raw.escape_debug()))
}

/// Label and value lines, without the empty ones.
fn facts(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| format!("{label}: {value}\n"))
        .collect()
}

fn html_as_markdown(html: &str) -> Result<String, String> {
    htmd::convert(html).map_err(|e| format!("The page could not be read: {e}"))
}

/// The text inside a file.
async fn file_text(name: &str, bytes: Vec<u8>) -> Result<String, String> {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    let name = name.to_string();
    // PDF and Office files take a while, and the PDF reader can panic on a
    // broken file: both are the blocking pool's business.
    tokio::task::spawn_blocking(move || match extension.as_str() {
        "docx" | "xlsx" | "xlsm" | "pptx" => crate::document_preview::bytes_as_text(&bytes, &name),
        "pdf" => crate::document_preview::pdf_text(&bytes),
        "html" | "htm" => html_as_markdown(&String::from_utf8_lossy(&bytes)),
        _ if bytes.contains(&0) => Err(format!("'{name}' is not a document with text")),
        _ => String::from_utf8(bytes).map_err(|_| format!("'{name}' is not a document with text")),
    })
    .await
    .map_err(|_| "The file is damaged and could not be read".to_string())?
}

// --- search and read ---------------------------------------------------------

/// One account, opened for reading.
pub struct Reader {
    api: Api,
    provider: ConnectorProvider,
}

impl Reader {
    pub async fn open(account: &ConnectorAccount) -> Result<Self, String> {
        ensure_readable(account)?;
        Ok(Self {
            api: Api::for_account(account).await?,
            provider: account.provider,
        })
    }

    /// What the account has for `query`, the best matches first; for an empty
    /// query what was changed last, where the service can say.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Item>, String> {
        let query: String = query
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(300)
            .collect();
        let limit = limit.clamp(1, MAX_RESULTS);
        let mut found = services::search(&self.api, self.provider, query.trim(), limit).await?;
        found.retain(|item| !item.id.is_empty());
        for item in &mut found {
            if item.title.is_empty() {
                item.title = "Untitled".to_string();
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    /// The text of what [`Self::search`] called `id`.
    pub async fn read(&self, id: &str) -> Result<Reading, String> {
        services::read(&self.api, self.provider, id).await
    }

    /// A reader of a local server that plays the service.
    #[cfg(test)]
    pub(crate) fn of_stand_in(provider: ConnectorProvider, address: &str) -> Self {
        Self {
            api: Api {
                credential: Credential::Bearer("fixture-token".to_string()),
                origin: "https://fixture.example.com".to_string(),
                identity: "1234".to_string(),
                stand_in: Some(address.to_string()),
            },
            provider,
        }
    }
}

pub(crate) fn ensure_readable(account: &ConnectorAccount) -> Result<(), String> {
    match readable(account) {
        Readable::Yes => Ok(()),
        Readable::Reconnect => Err(format!(
            "'{}' was connected before accounts could be read. Remove it and connect it again in Settings → Connectors.",
            account.label
        )),
        Readable::No => Err(format!(
            "{} has nothing that can be read",
            service_name(account.provider)
        )),
    }
}

// --- for chats ---------------------------------------------------------------

fn accounts_to_read() -> Vec<ConnectorAccount> {
    let accounts = connectors::config_file_path()
        .and_then(|path| connectors::load_config_impl(&path))
        .map(|catalog| catalog.accounts)
        .unwrap_or_default();
    accounts
        .into_iter()
        .filter(|account| readable(account) == Readable::Yes)
        .collect()
}

/// The two tools, naming the accounts there are, or nothing when there are none.
/// A calendar among them brings a third.
pub fn tool_defs() -> Vec<Value> {
    defs_for(&accounts_to_read())
}

fn defs_for(accounts: &[ConnectorAccount]) -> Vec<Value> {
    let names = |which: &dyn Fn(&&ConnectorAccount) -> bool| -> Vec<String> {
        accounts.iter().filter(which).map(named).collect()
    };
    let all = names(&|_| true);
    if all.is_empty() {
        return Vec::new();
    }
    let mut defs = crate::agent_tools::account_tool_defs(&all);
    let calendars = names(&|account| calendar::is_calendar(account.provider));
    if !calendars.is_empty() {
        defs.push(crate::agent_tools::calendar_tool_def(&calendars));
    }
    defs
}

/// The name a person gave an account, and the service it is at.
fn named(account: &ConnectorAccount) -> String {
    format!("{} ({})", account.label, service_name(account.provider))
}

/// Which accounts `wanted` means: an id, the name the person gave it, or a
/// service; all of them when it is empty.
fn choose(
    accounts: Vec<ConnectorAccount>,
    wanted: Option<&str>,
) -> Result<Vec<ConnectorAccount>, String> {
    let wanted = wanted.unwrap_or_default().trim().to_lowercase();
    if accounts.is_empty() {
        return Err("No connected account can be read".to_string());
    }
    if wanted.is_empty() {
        return Ok(accounts);
    }
    let names = |account: &ConnectorAccount| {
        let service = service_name(account.provider);
        [
            account.id.to_lowercase(),
            account.label.to_lowercase(),
            format!("{} ({service})", account.label).to_lowercase(),
            service.to_lowercase(),
            account.provider.as_str().to_string(),
        ]
    };
    // The first kind of name that fits decides, so that an account called
    // "Slack" is not mixed up with every Slack account.
    for kind in 0..5 {
        let found: Vec<_> = accounts
            .iter()
            .filter(|account| names(account)[kind] == wanted)
            .cloned()
            .collect();
        if !found.is_empty() {
            return Ok(found);
        }
    }
    let known: Vec<_> = accounts
        .iter()
        .map(|account| format!("'{}'", account.label))
        .collect();
    Err(format!(
        "There is no connected account '{wanted}'. Connected: {}",
        known.join(", ")
    ))
}

/// The titles of what was found lately, so that the question whether something
/// may be read can name it.
static FOUND: LazyLock<Mutex<VecDeque<(String, String)>>> = LazyLock::new(Default::default);
const REMEMBERED_TITLES: usize = 500;

fn remember_titles(account: &str, items: &[Item]) {
    for item in items {
        remember_title(account, &item.id, &item.title);
    }
}

fn remember_title(account: &str, id: &str, title: &str) {
    let mut found = FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    found.push_front((format!("{account}/{id}"), title.to_string()));
    found.truncate(REMEMBERED_TITLES);
}

/// A title as part of a question. It is somebody else's text, which must not look
/// like a question of its own.
fn one_line(title: &str) -> String {
    const MOST: usize = 160;
    let mut line: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MOST)
        .collect();
    if title.chars().count() > MOST {
        line.push('…');
    }
    line
}

fn title_of(account: &str, id: &str) -> Option<String> {
    let key = format!("{account}/{id}");
    let found = FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    found
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, title)| title.clone())
}

/// A search or a reading a chat asked for, checked and ready to be put to the
/// person.
pub enum ChatRequest {
    Search {
        accounts: Vec<ConnectorAccount>,
        query: String,
        limit: usize,
    },
    Read {
        account: ConnectorAccount,
        id: String,
        start: usize,
        max_chars: usize,
    },
    Calendar {
        accounts: Vec<ConnectorAccount>,
        window: calendar::Window,
        query: String,
        limit: usize,
    },
}

impl ChatRequest {
    pub fn search(args: &Value) -> Result<Self, String> {
        Self::search_in(accounts_to_read(), args)
    }

    fn search_in(accounts: Vec<ConnectorAccount>, args: &Value) -> Result<Self, String> {
        Ok(Self::Search {
            accounts: choose(accounts, args["account"].as_str())?,
            query: args["query"].as_str().unwrap_or_default().to_string(),
            limit: args["max_results"]
                .as_u64()
                .map_or(CHAT_RESULTS, |wanted| wanted as usize)
                .clamp(1, MAX_CHAT_RESULTS),
        })
    }

    pub fn read(args: &Value) -> Result<Self, String> {
        Self::read_in(accounts_to_read(), args)
    }

    fn read_in(accounts: Vec<ConnectorAccount>, args: &Value) -> Result<Self, String> {
        let wanted = args["account"].as_str().filter(|name| !name.is_empty());
        let mut accounts = choose(
            accounts,
            Some(wanted.ok_or("read_account_item needs the account of the item")?),
        )?;
        if accounts.len() > 1 {
            return Err(
                "Several accounts have this name. Use the account as search_accounts gave it."
                    .into(),
            );
        }
        let number = |name: &str| args[name].as_u64().map(|number| number as usize);
        Ok(Self::Read {
            account: accounts.remove(0),
            id: args["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("read_account_item needs the id of the item")?
                .to_string(),
            start: number("start_index").unwrap_or(0),
            max_chars: number("max_chars")
                .unwrap_or(DEFAULT_MAX_CHARS)
                .clamp(1, MAX_CHARS),
        })
    }

    pub fn calendar(args: &Value) -> Result<Self, String> {
        Self::calendar_in(accounts_to_read(), args)
    }

    fn calendar_in(mut accounts: Vec<ConnectorAccount>, args: &Value) -> Result<Self, String> {
        accounts.retain(|account| calendar::is_calendar(account.provider));
        if accounts.is_empty() {
            return Err("No calendar is connected".to_string());
        }
        Ok(Self::Calendar {
            accounts: choose(accounts, args["account"].as_str())?,
            window: calendar::Window::new(
                chrono::Local::now(),
                args["from"].as_str(),
                args["to"].as_str(),
            )?,
            query: args["query"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string(),
            limit: args["max_events"]
                .as_u64()
                .map_or(CALENDAR_EVENTS, |wanted| wanted as usize)
                .clamp(1, MAX_CALENDAR_EVENTS),
        })
    }

    /// The request that `tool` stands for.
    pub fn from_tool(tool: &str, args: &Value) -> Result<Self, String> {
        match tool {
            "search_accounts" => Self::search(args),
            "read_calendar" => Self::calendar(args),
            _ => Self::read(args),
        }
    }

    /// What the person is asked to allow.
    pub fn summary(&self) -> String {
        match self {
            Self::Calendar {
                accounts,
                window,
                query,
                ..
            } => {
                let accounts: Vec<_> = accounts.iter().map(named).collect();
                let about = if query.is_empty() {
                    String::new()
                } else {
                    format!(", only events with: {}", one_line(query))
                };
                format!(
                    "Read the calendar {}: {}{about}",
                    accounts.join(", "),
                    window.in_words()
                )
            }
            Self::Search {
                accounts, query, ..
            } => format!(
                "Search {}: {}",
                accounts.iter().map(named).collect::<Vec<_>>().join(", "),
                if query.trim().is_empty() {
                    "latest changes"
                } else {
                    query.trim()
                }
            ),
            Self::Read { account, id, .. } => {
                let title = title_of(&account.id, id).unwrap_or_else(|| id.clone());
                format!("Read from {}: {}", named(account), one_line(&title))
            }
        }
    }

    pub async fn run(self) -> Result<Value, String> {
        match self {
            Self::Calendar {
                accounts,
                window,
                query,
                limit,
            } => {
                let calls = accounts.iter().map(|account| async {
                    let reader = Reader::open(account).await?;
                    calendar::agenda(&reader.api, reader.provider, &window, &query, limit).await
                });
                let answers = futures_util::future::join_all(calls).await;
                agenda_of(&accounts, answers, &window, limit)
            }
            Self::Search {
                accounts,
                query,
                limit,
            } => {
                let searches = accounts.iter().map(|account| async {
                    Reader::open(account).await?.search(&query, limit).await
                });
                let answers = futures_util::future::join_all(searches).await;
                combined(&accounts, answers)
            }
            Self::Read {
                account,
                id,
                start,
                max_chars,
            } => {
                let reading = Reader::open(&account).await?.read(&id).await?;
                Ok(window(&reading, start, max_chars))
            }
        }
    }
}

/// The name a person gave `account`, unless two of `accounts` share it.
fn name_among<'a>(accounts: &'a [ConnectorAccount], account: &'a ConnectorAccount) -> &'a str {
    let same = |other: &&ConnectorAccount| other.label.eq_ignore_ascii_case(&account.label);
    if accounts.iter().filter(same).count() == 1 {
        &account.label
    } else {
        &account.id
    }
}

/// The events of all calendars in one list, in the order they happen.
fn agenda_of(
    accounts: &[ConnectorAccount],
    answers: Vec<Result<(Vec<Value>, bool), String>>,
    window: &calendar::Window,
    limit: usize,
) -> Result<Value, String> {
    let mut events = Vec::new();
    let mut problems = Vec::new();
    let mut more = false;
    for (account, answer) in accounts.iter().zip(answers) {
        let name = name_among(accounts, account);
        match answer {
            Ok((found, cut)) => {
                more |= cut;
                for mut event in found {
                    remember_title(&account.id, &text(&event, "/id"), &text(&event, "/title"));
                    event["account"] = name.into();
                    events.push(event);
                }
            }
            Err(error) => problems.push(serde_json::json!({ "account": name, "error": error })),
        }
    }
    if problems.len() == accounts.len() {
        let first = problems[0]["error"].as_str().unwrap_or_default();
        return Err(first.to_string());
    }
    // Days and times start with the date, and a day comes before its times.
    events.sort_by_key(|event| text(event, "/start"));
    more |= events.len() > limit;
    events.truncate(limit);
    let mut answer = window.described();
    answer["events"] = events.into();
    if more {
        answer["more"] = "There are more events than this. Ask for a shorter time.".into();
    }
    if !problems.is_empty() {
        answer["problems"] = problems.into();
    }
    Ok(answer)
}

fn combined(
    accounts: &[ConnectorAccount],
    answers: Vec<Result<Vec<Item>, String>>,
) -> Result<Value, String> {
    let mut results = Vec::new();
    let mut problems = Vec::new();
    for (account, answer) in accounts.iter().zip(answers) {
        let name = name_among(accounts, account);
        match answer {
            Ok(items) => {
                remember_titles(&account.id, &items);
                for item in items {
                    let mut item = serde_json::to_value(item).map_err(|e| e.to_string())?;
                    item["account"] = name.into();
                    results.push(item);
                }
            }
            Err(error) => problems.push(serde_json::json!({ "account": name, "error": error })),
        }
    }
    if results.is_empty() && problems.len() == accounts.len() {
        let first = problems[0]["error"].as_str().unwrap_or_default();
        return Err(first.to_string());
    }
    let mut answer = serde_json::json!({ "results": results });
    if !problems.is_empty() {
        answer["problems"] = problems.into();
    }
    Ok(answer)
}

fn window(reading: &Reading, start: usize, max_chars: usize) -> Value {
    let total = reading.text.chars().count();
    let text: String = reading.text.chars().skip(start).take(max_chars).collect();
    let end = start.saturating_add(max_chars);
    let mut answer = serde_json::json!({
        "title": reading.title,
        "url": reading.url,
        "content": text,
        "total_chars": total,
        "truncated": end < total,
    });
    if let Some(updated_at) = &reading.updated_at {
        answer["updated_at"] = updated_at.as_str().into();
    }
    if end < total {
        answer["next_start_index"] = end.into();
    }
    answer
}

// --- commands ----------------------------------------------------------------

/// Whether each connected account can be read, by its id.
#[tauri::command]
pub fn connectors_readable() -> Result<HashMap<String, Readable>, String> {
    let catalog = connectors::load_config_impl(&connectors::config_file_path()?)?;
    let accounts = catalog.accounts.into_iter();
    Ok(accounts
        .map(|account| (account.id.clone(), readable(&account)))
        .collect())
}

/// The tools a chat gets for the accounts, already naming them.
#[tauri::command]
pub fn account_tools() -> Vec<Value> {
    tool_defs()
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub async fn tool_search_accounts(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    query: String,
    account: Option<String>,
    max_results: Option<usize>,
    turn_id: Option<String>,
    tool_call_id: Option<String>,
    checkpoint_id: Option<String>,
) -> Result<Value, String> {
    let request = ChatRequest::search(
        &serde_json::json!({ "query": query, "account": account, "max_results": max_results }),
    )?;
    let call = crate::web::NetworkCall {
        tool: "search_accounts",
        summary: request.summary(),
        turn_id,
        tool_call_id,
        checkpoint_id,
    };
    crate::web::run_network_tool(&app, state.inner(), call, request.run()).await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub async fn tool_read_calendar(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    account: Option<String>,
    from: Option<String>,
    to: Option<String>,
    query: Option<String>,
    max_events: Option<usize>,
    turn_id: Option<String>,
    tool_call_id: Option<String>,
    checkpoint_id: Option<String>,
) -> Result<Value, String> {
    let request = ChatRequest::calendar(&serde_json::json!({
        "account": account, "from": from, "to": to, "query": query, "max_events": max_events,
    }))?;
    let call = crate::web::NetworkCall {
        tool: "read_calendar",
        summary: request.summary(),
        turn_id,
        tool_call_id,
        checkpoint_id,
    };
    crate::web::run_network_tool(&app, state.inner(), call, request.run()).await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub async fn tool_read_account_item(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    account: String,
    id: String,
    start_index: Option<usize>,
    max_chars: Option<usize>,
    turn_id: Option<String>,
    tool_call_id: Option<String>,
    checkpoint_id: Option<String>,
) -> Result<Value, String> {
    let request = ChatRequest::read(&serde_json::json!({
        "account": account, "id": id, "start_index": start_index, "max_chars": max_chars,
    }))?;
    let call = crate::web::NetworkCall {
        tool: "read_account_item",
        summary: request.summary(),
        turn_id,
        tool_call_id,
        checkpoint_id,
    };
    crate::web::run_network_tool(&app, state.inner(), call, request.run()).await
}
