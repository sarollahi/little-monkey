//! One search and one read per service. Endpoints, parameters and fields are
//! taken from each service's own API reference; nothing here was tried against
//! a live account (`docs/limitations.md` says so).

use futures_util::future::{join, join_all};
use reqwest::Method;
use serde_json::{json, Value};

use super::{calendar, facts, file_text, list, part, parts, some, text, Api, Item, Reading};
use crate::connectors::ConnectorProvider;

pub(super) async fn search(
    api: &Api,
    provider: ConnectorProvider,
    query: &str,
    limit: usize,
) -> Result<Vec<Item>, String> {
    match provider {
        ConnectorProvider::Github => search_github(query, limit).await,
        ConnectorProvider::Slack => search_slack(api, query).await,
        ConnectorProvider::Notion => search_notion(api, query, limit).await,
        ConnectorProvider::Jira => search_jira(api, query, limit).await,
        ConnectorProvider::GoogleDrive => search_google_drive(api, query, limit).await,
        ConnectorProvider::MicrosoftGraph => search_microsoft(api, query, limit).await,
        ConnectorProvider::Linear => search_linear(api, query, limit).await,
        ConnectorProvider::Asana => search_asana(api, query, limit).await,
        ConnectorProvider::Dropbox => search_dropbox(api, query, limit).await,
        ConnectorProvider::Box => search_box(api, query, limit).await,
        ConnectorProvider::Airtable => search_airtable(api, query).await,
        ConnectorProvider::Zendesk => search_zendesk(api, query, limit).await,
        ConnectorProvider::Hubspot => search_hubspot(api, query, limit).await,
        ConnectorProvider::Gitlab => search_gitlab(api, query, limit).await,
        ConnectorProvider::GoogleCalendar | ConnectorProvider::OutlookCalendar => {
            calendar::search(api, provider, chrono::Local::now(), query, limit).await
        }
        ConnectorProvider::Discord | ConnectorProvider::S3 | ConnectorProvider::Extension => {
            Err("This account cannot be searched".to_string())
        }
    }
}

pub(super) async fn read(
    api: &Api,
    provider: ConnectorProvider,
    id: &str,
) -> Result<Reading, String> {
    match provider {
        ConnectorProvider::Github => read_github(id).await,
        ConnectorProvider::Slack => read_slack(api, id).await,
        ConnectorProvider::Notion => read_notion(api, id).await,
        ConnectorProvider::Jira => read_jira(api, id).await,
        ConnectorProvider::GoogleDrive => read_google_drive(api, id).await,
        ConnectorProvider::MicrosoftGraph => read_microsoft(api, id).await,
        ConnectorProvider::Linear => read_linear(api, id).await,
        ConnectorProvider::Asana => read_asana(api, id).await,
        ConnectorProvider::Dropbox => read_dropbox(api, id).await,
        ConnectorProvider::Box => read_box(api, id).await,
        ConnectorProvider::Airtable => read_airtable(api, id).await,
        ConnectorProvider::Zendesk => read_zendesk(api, id).await,
        ConnectorProvider::Hubspot => read_hubspot(api, id).await,
        ConnectorProvider::Gitlab => read_gitlab(api, id).await,
        ConnectorProvider::GoogleCalendar | ConnectorProvider::OutlookCalendar => {
            calendar::read(api, provider, &chrono::Local, id).await
        }
        ConnectorProvider::Discord | ConnectorProvider::S3 | ConnectorProvider::Extension => {
            Err("This account cannot be read".to_string())
        }
    }
}

/// How much of a conversation under an issue or a ticket is read.
const COMMENTS: &str = "100";

fn item(value: &Value, id: String, title: &str, kind: &str, url: String, updated: &str) -> Item {
    Item {
        id,
        title: text(value, title),
        kind: kind.to_string(),
        url,
        updated_at: some(text(value, updated)),
        excerpt: None,
    }
}

/// Searches that belong together: what worked counts, and only when nothing did
/// is it an error.
fn together(answers: Vec<Result<Vec<Item>, String>>) -> Result<Vec<Item>, String> {
    let mut found = Vec::new();
    let mut error = None;
    let mut worked = false;
    for answer in answers {
        match answer {
            Ok(items) => {
                worked = true;
                found.push(items.into_iter());
            }
            Err(message) => error = error.or(Some(message)),
        }
    }
    if let (false, Some(error)) = (worked, error) {
        return Err(error);
    }
    // In turns, so that a full first list does not push out the others.
    let mut mixed = Vec::new();
    loop {
        let before = mixed.len();
        mixed.extend(found.iter_mut().filter_map(Iterator::next));
        if mixed.len() == before {
            return Ok(mixed);
        }
    }
}

fn comment(author: &str, when: &str, body: &str) -> String {
    let author = if author.is_empty() { "Someone" } else { author };
    let day = when.get(..10).unwrap_or(when);
    format!("\n**{author}** ({day}):\n{}\n", body.trim())
}

fn with_comments(text: String, comments: &str) -> String {
    if comments.is_empty() {
        text
    } else {
        format!("{text}\n## Comments\n{comments}")
    }
}

// --- Google Drive ------------------------------------------------------------

const GOOGLE: &str = "https://www.googleapis.com";
const GOOGLE_APPS: &str = "application/vnd.google-apps.";

async fn search_google_drive(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let escaped = query.replace('\\', "\\\\").replace('\'', "\\'");
    let mut filter =
        "trashed = false and mimeType != 'application/vnd.google-apps.folder'".to_string();
    if !query.is_empty() {
        filter.push_str(&format!(
            " and (name contains '{escaped}' or fullText contains '{escaped}')"
        ));
    }
    let limit = limit.to_string();
    let mut parameters = vec![
        ("q", filter.as_str()),
        ("pageSize", &limit),
        ("fields", "files(id,name,mimeType,modifiedTime,webViewLink)"),
        ("supportsAllDrives", "true"),
        ("includeItemsFromAllDrives", "true"),
    ];
    if query.is_empty() {
        // Drive ranks a search itself and refuses another order for it.
        parameters.push(("orderBy", "modifiedTime desc"));
    }
    let answer = api
        .get(api.url(GOOGLE, &["drive", "v3", "files"], &parameters)?)
        .await?;
    Ok(list(&answer, "/files")
        .iter()
        .map(|file| {
            let kind = match text(file, "/mimeType").strip_prefix(GOOGLE_APPS) {
                Some("document") => "Google Doc",
                Some("spreadsheet") => "Google Sheet",
                Some("presentation") => "Google Slides",
                _ => "file",
            };
            item(
                file,
                text(file, "/id"),
                "/name",
                kind,
                text(file, "/webViewLink"),
                "/modifiedTime",
            )
        })
        .collect())
}

async fn read_google_drive(api: &Api, id: &str) -> Result<Reading, String> {
    let path = ["drive", "v3", "files", part(id)?];
    let file = api
        .get(api.url(
            GOOGLE,
            &path,
            &[
                ("fields", "id,name,mimeType,modifiedTime,webViewLink"),
                ("supportsAllDrives", "true"),
            ],
        )?)
        .await?;
    let name = text(&file, "/name");
    let media_type = text(&file, "/mimeType");
    let text_of_file = match media_type.strip_prefix(GOOGLE_APPS) {
        Some(kind) => {
            let format = match kind {
                "document" => "text/markdown",
                // The first sheet; the API exports no more as text.
                "spreadsheet" => "text/csv",
                "presentation" => "text/plain",
                other => return Err(format!("A Google {other} has no text to read")),
            };
            let url = api.url(
                GOOGLE,
                &["drive", "v3", "files", part(id)?, "export"],
                &[("mimeType", format)],
            )?;
            String::from_utf8_lossy(&api.file(Method::GET, url, &[]).await?).into_owned()
        }
        None => {
            let url = api.url(
                GOOGLE,
                &path,
                &[("alt", "media"), ("supportsAllDrives", "true")],
            )?;
            file_text(&name, api.file(Method::GET, url, &[]).await?).await?
        }
    };
    Ok(Reading {
        title: name,
        url: text(&file, "/webViewLink"),
        updated_at: some(text(&file, "/modifiedTime")),
        text: text_of_file,
    })
}

// --- Microsoft OneDrive and SharePoint ---------------------------------------

const GRAPH: &str = "https://graph.microsoft.com";

async fn search_microsoft(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let limit = limit.to_string();
    let url = if query.is_empty() {
        api.url(
            GRAPH,
            &["v1.0", "me", "drive", "root", "children"],
            &[("$top", &limit), ("$orderby", "lastModifiedDateTime desc")],
        )?
    } else {
        // A slash would end this part of the address even when it is escaped.
        let query = query.replace('\'', "''").replace(['/', '\\'], " ");
        api.url(
            GRAPH,
            &["v1.0", "me", "drive", &format!("search(q='{query}')")],
            &[("$top", &limit)],
        )?
    };
    let answer = api.get(url).await?;
    Ok(list(&answer, "/value")
        .iter()
        .filter(|file| file.get("folder").is_none() && file.pointer("/remoteItem/folder").is_none())
        .map(|file| {
            // Something shared by someone else lives in that person's drive.
            let source = file.get("remoteItem").unwrap_or(file);
            let drive = text(source, "/parentReference/driveId");
            let id = text(source, "/id");
            let id = if drive.is_empty() || id.is_empty() {
                String::new()
            } else {
                format!("{drive}/{id}")
            };
            item(
                file,
                id,
                "/name",
                "file",
                text(file, "/webUrl"),
                "/lastModifiedDateTime",
            )
        })
        .collect())
}

async fn read_microsoft(api: &Api, id: &str) -> Result<Reading, String> {
    let [drive, id] = parts(id)?;
    let path = ["v1.0", "drives", drive, "items", id];
    let file = api.get(api.url(GRAPH, &path, &[])?).await?;
    let name = text(&file, "/name");
    let content = api.url(
        GRAPH,
        &["v1.0", "drives", drive, "items", id, "content"],
        &[],
    )?;
    Ok(Reading {
        text: file_text(&name, api.file(Method::GET, content, &[]).await?).await?,
        title: name,
        url: text(&file, "/webUrl"),
        updated_at: some(text(&file, "/lastModifiedDateTime")),
    })
}

// --- Dropbox -----------------------------------------------------------------

const DROPBOX: &str = "https://api.dropboxapi.com";
const DROPBOX_CONTENT: &str = "https://content.dropboxapi.com";

fn dropbox_link(file: &Value) -> String {
    let mut link = url::Url::parse("https://www.dropbox.com/home").expect("a valid address");
    if let Ok(mut path) = link.path_segments_mut() {
        path.extend(
            text(file, "/path_display")
                .split('/')
                .filter(|name| !name.is_empty()),
        );
    }
    link.to_string()
}

async fn search_dropbox(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let (endpoint, body) = if query.is_empty() {
        (
            "list_folder",
            json!({ "path": "", "recursive": true, "limit": 200 }),
        )
    } else {
        (
            "search_v2",
            json!({ "query": query, "options": { "max_results": limit } }),
        )
    };
    let url = api.url(DROPBOX, &["2", "files", endpoint], &[])?;
    let answer = api.call(Method::POST, url, &[], Some(&body)).await?;
    let found: Vec<&Value> = if query.is_empty() {
        list(&answer, "/entries").iter().collect()
    } else {
        list(&answer, "/matches")
            .iter()
            .filter_map(|found| found.pointer("/metadata/metadata"))
            .collect()
    };
    let mut items: Vec<Item> = found
        .into_iter()
        .filter(|file| text(file, "/.tag") == "file")
        .map(|file| {
            item(
                file,
                text(file, "/id"),
                "/name",
                "file",
                dropbox_link(file),
                "/server_modified",
            )
        })
        .collect();
    if query.is_empty() {
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    }
    Ok(items)
}

/// The parameters of a Dropbox file request travel in a header, which takes no
/// character beyond ASCII.
fn dropbox_argument(argument: &Value) -> (&'static str, String) {
    let mut header = String::new();
    for c in argument.to_string().chars() {
        if c.is_ascii() && c != '\u{7f}' {
            header.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                header.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    ("dropbox-api-arg", header)
}

async fn read_dropbox(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let url = api.url(DROPBOX, &["2", "files", "get_metadata"], &[])?;
    let file = api
        .call(Method::POST, url, &[], Some(&json!({ "path": id })))
        .await?;
    let mut name = text(&file, "/name");
    let bytes = if file["is_downloadable"] == json!(false) {
        // Paper and the like exist only as an export.
        let offered: Vec<_> = list(&file, "/export_info/export_options")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let format = ["markdown", "html", "docx", "txt"]
            .into_iter()
            .find(|wanted| offered.contains(wanted))
            .map_or_else(|| text(&file, "/export_info/export_as"), str::to_string);
        name = format!("{name}.{format}");
        let argument = dropbox_argument(&json!({ "path": id, "export_format": format }));
        let url = api.url(DROPBOX_CONTENT, &["2", "files", "export"], &[])?;
        api.file(Method::POST, url, &[argument]).await?
    } else {
        let argument = dropbox_argument(&json!({ "path": id }));
        let url = api.url(DROPBOX_CONTENT, &["2", "files", "download"], &[])?;
        api.file(Method::POST, url, &[argument]).await?
    };
    Ok(Reading {
        text: file_text(&name, bytes).await?,
        title: text(&file, "/name"),
        url: dropbox_link(&file),
        updated_at: some(text(&file, "/server_modified")),
    })
}

// --- Box ---------------------------------------------------------------------

const BOX: &str = "https://api.box.com";

fn box_link(id: &str) -> String {
    format!("https://app.box.com/file/{id}")
}

async fn search_box(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let limit = limit.to_string();
    let url = if query.is_empty() {
        api.url(
            BOX,
            &["2.0", "folders", "0", "items"],
            &[
                ("limit", "200"),
                ("fields", "name,modified_at"),
                ("sort", "date"),
                ("direction", "DESC"),
            ],
        )?
    } else {
        api.url(
            BOX,
            &["2.0", "search"],
            &[
                ("query", query),
                ("type", "file"),
                ("limit", &limit),
                ("fields", "name,modified_at"),
            ],
        )?
    };
    let answer = api.get(url).await?;
    Ok(list(&answer, "/entries")
        .iter()
        .filter(|entry| text(entry, "/type") == "file")
        .map(|file| {
            let id = text(file, "/id");
            let link = box_link(&id);
            item(file, id, "/name", "file", link, "/modified_at")
        })
        .collect())
}

async fn read_box(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let url = api.url(
        BOX,
        &["2.0", "files", id],
        &[("fields", "name,modified_at")],
    )?;
    let file = api.get(url).await?;
    let name = text(&file, "/name");
    let content = api.url(BOX, &["2.0", "files", id, "content"], &[])?;
    Ok(Reading {
        text: file_text(&name, api.file(Method::GET, content, &[]).await?).await?,
        title: name,
        url: box_link(id),
        updated_at: some(text(&file, "/modified_at")),
    })
}

// --- Linear ------------------------------------------------------------------

const LINEAR: &str = "https://api.linear.app";

async fn linear(api: &Api, query: &str, variables: Value) -> Result<Value, String> {
    let url = api.url(LINEAR, &["graphql"], &[])?;
    let body = json!({ "query": query, "variables": variables });
    let answer = api.call(Method::POST, url, &[], Some(&body)).await?;
    if answer["data"].is_null() {
        let message = text(&answer, "/errors/0/message");
        return Err(format!("Linear refused the request: {message}"));
    }
    Ok(answer)
}

async fn search_linear(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    const ISSUE: &str = "id identifier title url updatedAt state { name }";
    let issues = async {
        let (request, variables, found) = if query.is_empty() {
            (
                format!("query($first: Int) {{ issues(first: $first, orderBy: updatedAt) {{ nodes {{ {ISSUE} }} }} }}"),
                json!({ "first": limit }),
                "/data/issues/nodes",
            )
        } else {
            (
                format!("query($term: String!, $first: Int) {{ searchIssues(term: $term, first: $first) {{ nodes {{ {ISSUE} }} }} }}"),
                json!({ "term": query, "first": limit }),
                "/data/searchIssues/nodes",
            )
        };
        let answer = linear(api, &request, variables).await?;
        let nodes = list(&answer, found).iter();
        Ok(nodes
            .map(|issue| {
                let id = format!("issue:{}", text(issue, "/id"));
                let mut found = item(
                    issue,
                    id,
                    "/title",
                    "issue",
                    text(issue, "/url"),
                    "/updatedAt",
                );
                found.title = format!("{} {}", text(issue, "/identifier"), found.title);
                found.excerpt = some(text(issue, "/state/name"));
                found
            })
            .collect())
    };
    let documents = async {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let request = "query($term: String!, $first: Int) { searchDocuments(term: $term, first: $first) { nodes { id title url updatedAt } } }";
        let answer = linear(api, request, json!({ "term": query, "first": limit })).await?;
        let nodes = list(&answer, "/data/searchDocuments/nodes").iter();
        Ok(nodes
            .map(|document| {
                let id = format!("document:{}", text(document, "/id"));
                item(
                    document,
                    id,
                    "/title",
                    "document",
                    text(document, "/url"),
                    "/updatedAt",
                )
            })
            .collect())
    };
    let (issues, documents) = join(issues, documents).await;
    together(vec![issues, documents])
}

async fn read_linear(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    if let Some(id) = id.strip_prefix("document:") {
        let request = "query($id: String!) { document(id: $id) { title url updatedAt content } }";
        let answer = linear(api, request, json!({ "id": id })).await?;
        let document = &answer["data"]["document"];
        return Ok(Reading {
            title: text(document, "/title"),
            url: text(document, "/url"),
            updated_at: some(text(document, "/updatedAt")),
            text: text(document, "/content"),
        });
    }
    let request = "query($id: String!) { issue(id: $id) { identifier title description url updatedAt dueDate priorityLabel state { name } assignee { name } project { name } comments(first: 100) { nodes { body createdAt user { name } } } } }";
    let id = id.strip_prefix("issue:").unwrap_or(id);
    let answer = linear(api, request, json!({ "id": id })).await?;
    let issue = &answer["data"]["issue"];
    // Newest first is how they come.
    let comments: String = list(issue, "/comments/nodes")
        .iter()
        .rev()
        .map(|said| {
            comment(
                &text(said, "/user/name"),
                &text(said, "/createdAt"),
                &text(said, "/body"),
            )
        })
        .collect();
    let title = format!("{} {}", text(issue, "/identifier"), text(issue, "/title"));
    let facts = facts(&[
        ("State", text(issue, "/state/name")),
        ("Priority", text(issue, "/priorityLabel")),
        ("Assignee", text(issue, "/assignee/name")),
        ("Project", text(issue, "/project/name")),
        ("Due", text(issue, "/dueDate")),
    ]);
    let body = format!("# {title}\n\n{facts}\n{}\n", text(issue, "/description"));
    Ok(Reading {
        title,
        url: text(issue, "/url"),
        updated_at: some(text(issue, "/updatedAt")),
        text: with_comments(body, &comments),
    })
}

// --- Asana -------------------------------------------------------------------

const ASANA: &str = "https://app.asana.com";
const MAX_WORKSPACES: usize = 5;

async fn search_asana(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let url = api.url(ASANA, &["api", "1.0", "workspaces"], &[("limit", "100")])?;
    let workspaces = api.get(url).await?;
    let limit = limit.to_string();
    let searches = list(&workspaces, "/data")
        .iter()
        .take(MAX_WORKSPACES)
        .map(|workspace| {
            let workspace = text(workspace, "/gid");
            let limit = &limit;
            async move {
                // The search that every plan has; with no query it lists what the
                // person worked with last.
                let url = api.url(
                    ASANA,
                    &["api", "1.0", "workspaces", part(&workspace)?, "typeahead"],
                    &[
                        ("resource_type", "task"),
                        ("query", query),
                        ("count", limit),
                        ("opt_fields", "name"),
                    ],
                )?;
                let answer = api.get(url).await?;
                let tasks = list(&answer, "/data").iter();
                Ok(tasks
                    .map(|task| {
                        let id = text(task, "/gid");
                        let link = format!("https://app.asana.com/0/0/{id}");
                        item(task, id, "/name", "task", link, "/modified_at")
                    })
                    .collect())
            }
        });
    together(join_all(searches).await)
}

async fn read_asana(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let fields = "name,notes,completed,due_on,assignee.name,permalink_url,modified_at";
    let task = api.url(
        ASANA,
        &["api", "1.0", "tasks", id],
        &[("opt_fields", fields)],
    )?;
    let stories = api.url(
        ASANA,
        &["api", "1.0", "tasks", id, "stories"],
        &[
            (
                "opt_fields",
                "text,created_at,created_by.name,resource_subtype",
            ),
            ("limit", COMMENTS),
        ],
    )?;
    let (task, stories) = join(api.get(task), api.get(stories)).await;
    let task = &task?["data"];
    // Without the permission for comments the task itself is still worth having.
    let comments: String = list(&stories.unwrap_or_default(), "/data")
        .iter()
        .filter(|story| text(story, "/resource_subtype") == "comment_added")
        .map(|story| {
            comment(
                &text(story, "/created_by/name"),
                &text(story, "/created_at"),
                &text(story, "/text"),
            )
        })
        .collect();
    let title = text(task, "/name");
    let done = if task["completed"] == json!(true) {
        "done"
    } else {
        "open"
    };
    let facts = facts(&[
        ("State", done.to_string()),
        ("Assignee", text(task, "/assignee/name")),
        ("Due", text(task, "/due_on")),
    ]);
    let body = format!("# {title}\n\n{facts}\n{}\n", text(task, "/notes"));
    Ok(Reading {
        title,
        url: text(task, "/permalink_url"),
        updated_at: some(text(task, "/modified_at")),
        text: with_comments(body, &comments),
    })
}

// --- Airtable ----------------------------------------------------------------

const AIRTABLE: &str = "https://api.airtable.com";
const MAX_BASES: usize = 20;
const MAX_RECORD_PAGES: usize = 5;

/// Airtable has no search, so this finds tables, by the names of the base, the
/// table and its columns. The ones that do not match come after: a person's
/// word for a table is often not its name.
async fn search_airtable(api: &Api, query: &str) -> Result<Vec<Item>, String> {
    let bases = api
        .get(api.url(AIRTABLE, &["v0", "meta", "bases"], &[])?)
        .await?;
    let searches = list(&bases, "/bases")
        .iter()
        .take(MAX_BASES)
        .map(|base| async move {
            let id = text(base, "/id");
            let url = api.url(
                AIRTABLE,
                &["v0", "meta", "bases", part(&id)?, "tables"],
                &[],
            )?;
            let answer = api.get(url).await?;
            let tables = list(&answer, "/tables").iter();
            Ok(tables
                .map(|table| {
                    let table_id = text(table, "/id");
                    let columns: Vec<_> = list(table, "/fields")
                        .iter()
                        .map(|field| text(field, "/name"))
                        .collect();
                    Item {
                        id: format!("{id}/{table_id}"),
                        title: format!("{} / {}", text(base, "/name"), text(table, "/name")),
                        kind: "table".to_string(),
                        url: format!("https://airtable.com/{id}/{table_id}"),
                        updated_at: None,
                        excerpt: some(columns.join(", ")),
                    }
                })
                .collect::<Vec<_>>())
        });
    let mut tables = together(join_all(searches).await)?;
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    tables.sort_by_key(|table| {
        let title = table.title.to_lowercase();
        let columns = table.excerpt.as_deref().unwrap_or_default().to_lowercase();
        let score: usize = words
            .iter()
            .map(|word| 2 * usize::from(title.contains(word)) + usize::from(columns.contains(word)))
            .sum();
        std::cmp::Reverse(score)
    });
    Ok(tables)
}

/// A cell the way a person reads it.
fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(values) => values.iter().map(cell).collect::<Vec<_>>().join(", "),
        Value::Object(fields) => ["name", "email", "filename", "url", "text"]
            .iter()
            .find_map(|key| fields.get(*key).and_then(Value::as_str))
            .map_or_else(|| value.to_string(), str::to_string),
        other => other.to_string(),
    }
}

fn csv_line(cells: impl Iterator<Item = String>) -> String {
    let cells: Vec<_> = cells
        .map(|cell| {
            if cell.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell
            }
        })
        .collect();
    cells.join(",") + "\n"
}

async fn read_airtable(api: &Api, id: &str) -> Result<Reading, String> {
    let [base, table] = parts(id)?;
    let schema = api
        .get(api.url(AIRTABLE, &["v0", "meta", "bases", base, "tables"], &[])?)
        .await?;
    let found = list(&schema, "/tables")
        .iter()
        .find(|known| text(known, "/id") == table)
        .ok_or("This table does not exist any more")?;
    let columns: Vec<String> = list(found, "/fields")
        .iter()
        .map(|field| text(field, "/name"))
        .collect();
    let mut csv = csv_line(columns.iter().cloned());
    let mut offset = String::new();
    for page in 0.. {
        let mut parameters = vec![("pageSize", "100")];
        if !offset.is_empty() {
            parameters.push(("offset", offset.as_str()));
        }
        let answer = api
            .get(api.url(AIRTABLE, &["v0", base, table], &parameters)?)
            .await?;
        for record in list(&answer, "/records") {
            csv.push_str(&csv_line(
                columns
                    .iter()
                    .map(|column| cell(&record["fields"][column.as_str()])),
            ));
        }
        offset = text(&answer, "/offset");
        if offset.is_empty() {
            break;
        }
        if page + 1 == MAX_RECORD_PAGES {
            csv.push_str("\n(The table has more records than were read.)\n");
            break;
        }
    }
    Ok(Reading {
        title: text(found, "/name"),
        url: format!("https://airtable.com/{base}/{table}"),
        updated_at: None,
        text: csv,
    })
}

// --- Zendesk -----------------------------------------------------------------

async fn search_zendesk(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let limit = limit.to_string();
    let wanted = format!("type:ticket {query}");
    let mut parameters = vec![("query", wanted.trim()), ("per_page", &limit)];
    if query.is_empty() {
        parameters.extend([("sort_by", "updated_at"), ("sort_order", "desc")]);
    }
    let url = api.url(&api.origin, &["api", "v2", "search.json"], &parameters)?;
    let answer = api.get(url).await?;
    Ok(list(&answer, "/results")
        .iter()
        .map(|ticket| {
            let id = text(ticket, "/id");
            let link = format!("{}/agent/tickets/{id}", api.origin);
            let mut found = item(ticket, id, "/subject", "ticket", link, "/updated_at");
            found.excerpt = some(text(ticket, "/status"));
            found
        })
        .collect())
}

async fn read_zendesk(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let ticket = api.url(
        &api.origin,
        &["api", "v2", "tickets", &format!("{id}.json")],
        &[],
    )?;
    let comments = api.url(
        &api.origin,
        &["api", "v2", "tickets", id, "comments.json"],
        &[("include", "users"), ("per_page", COMMENTS)],
    )?;
    let (ticket, comments) = join(api.get(ticket), api.get(comments)).await;
    let (ticket, comments) = (&ticket?["ticket"], comments?);
    let people = list(&comments, "/users");
    let said: String = list(&comments, "/comments")
        .iter()
        .map(|said| {
            let author = people
                .iter()
                .find(|person| person["id"] == said["author_id"])
                .map(|person| text(person, "/name"))
                .unwrap_or_default();
            let internal = if said["public"] == json!(false) {
                " (internal note)"
            } else {
                ""
            };
            let body = some(text(said, "/plain_body")).unwrap_or_else(|| text(said, "/body"));
            comment(
                &format!("{author}{internal}"),
                &text(said, "/created_at"),
                &body,
            )
        })
        .collect();
    let title = format!("#{id} {}", text(ticket, "/subject"));
    let facts = facts(&[
        ("Status", text(ticket, "/status")),
        ("Priority", text(ticket, "/priority")),
        ("Created", text(ticket, "/created_at")),
    ]);
    Ok(Reading {
        // The first comment is the ticket's description.
        text: format!("# {title}\n\n{facts}{said}"),
        title,
        url: format!("{}/agent/tickets/{id}", api.origin),
        updated_at: some(text(ticket, "/updated_at")),
    })
}

// --- HubSpot -----------------------------------------------------------------

const HUBSPOT: &str = "https://api.hubapi.com";

struct Records {
    object: &'static str,
    kind: &'static str,
    /// Its number in the address of a record's page.
    page: &'static str,
    properties: &'static [&'static str],
}

const HUBSPOT_RECORDS: [Records; 3] = [
    Records {
        object: "contacts",
        kind: "contact",
        page: "0-1",
        properties: &[
            "firstname",
            "lastname",
            "email",
            "phone",
            "company",
            "jobtitle",
            "lifecyclestage",
            "city",
            "country",
            "lastmodifieddate",
        ],
    },
    Records {
        object: "companies",
        kind: "company",
        page: "0-2",
        properties: &[
            "name",
            "domain",
            "phone",
            "industry",
            "numberofemployees",
            "annualrevenue",
            "city",
            "country",
            "description",
            "hs_lastmodifieddate",
        ],
    },
    Records {
        object: "deals",
        kind: "deal",
        page: "0-3",
        properties: &[
            "dealname",
            "amount",
            "dealstage",
            "pipeline",
            "closedate",
            "dealtype",
            "description",
            "hs_lastmodifieddate",
        ],
    },
];

fn hubspot_title(record: &Value) -> String {
    let property = |name: &str| text(record, &format!("/properties/{name}"));
    let person = format!("{} {}", property("firstname"), property("lastname"));
    [
        person.trim().to_string(),
        property("name"),
        property("dealname"),
        property("email"),
    ]
    .into_iter()
    .find(|title| !title.is_empty())
    .unwrap_or_default()
}

fn hubspot_link(api: &Api, records: &Records, id: &str) -> String {
    format!(
        "https://app.hubspot.com/contacts/{}/record/{}/{id}",
        api.identity, records.page
    )
}

async fn search_hubspot(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let searches = HUBSPOT_RECORDS.iter().map(|records| async move {
        let changed = records.properties[records.properties.len() - 1];
        let mut body = json!({ "limit": limit, "properties": records.properties });
        if query.is_empty() {
            body["sorts"] = json!([{ "propertyName": changed, "direction": "DESCENDING" }]);
        } else {
            body["query"] = query.into();
        }
        let url = api.url(
            HUBSPOT,
            &["crm", "v3", "objects", records.object, "search"],
            &[],
        )?;
        let answer = api.call(Method::POST, url, &[], Some(&body)).await?;
        Ok(list(&answer, "/results")
            .iter()
            .map(|record| {
                let id = text(record, "/id");
                let link = hubspot_link(api, records, &id);
                let id = format!("{}/{id}", records.object);
                let mut found = item(record, id, "/none", records.kind, link, "/updatedAt");
                found.title = hubspot_title(record);
                found.excerpt = some(text(record, "/properties/company"))
                    .or_else(|| some(text(record, "/properties/domain")))
                    .or_else(|| some(text(record, "/properties/amount")));
                found
            })
            .collect())
    });
    together(join_all(searches).await)
}

async fn read_hubspot(api: &Api, id: &str) -> Result<Reading, String> {
    let [object, id] = parts(id)?;
    let records = HUBSPOT_RECORDS
        .iter()
        .find(|records| records.object == object)
        .ok_or_else(|| format!("'{object}' cannot be read from HubSpot"))?;
    let url = api.url(
        HUBSPOT,
        &["crm", "v3", "objects", records.object, id],
        &[("properties", &records.properties.join(","))],
    )?;
    let record = api.get(url).await?;
    let title = hubspot_title(&record);
    let facts: Vec<_> = records
        .properties
        .iter()
        .map(|name| (*name, text(&record, &format!("/properties/{name}"))))
        .collect();
    Ok(Reading {
        text: format!("# {title}\n\n{}", self::facts(&facts)),
        title,
        url: hubspot_link(api, records, id),
        updated_at: some(text(&record, "/updatedAt")),
    })
}

// --- GitLab ------------------------------------------------------------------

const GITLAB_KINDS: [(&str, &str); 2] = [("issues", "issue"), ("merge_requests", "merge request")];

async fn search_gitlab(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let limit = limit.to_string();
    let limit = limit.as_str();
    let searches = GITLAB_KINDS.map(|(kind, name)| async move {
        let url = if query.is_empty() {
            api.url(
                &api.origin,
                &["api", "v4", kind],
                &[
                    ("scope", "assigned_to_me"),
                    ("order_by", "updated_at"),
                    ("per_page", limit),
                ],
            )?
        } else {
            api.url(
                &api.origin,
                &["api", "v4", "search"],
                &[("scope", kind), ("search", query), ("per_page", limit)],
            )?
        };
        let answer = api.get(url).await?;
        Ok(list(&answer, "")
            .iter()
            .map(|found| {
                let id = format!(
                    "{kind}/{}/{}",
                    text(found, "/project_id"),
                    text(found, "/iid")
                );
                let mut item = item(
                    found,
                    id,
                    "/title",
                    name,
                    text(found, "/web_url"),
                    "/updated_at",
                );
                item.excerpt = some(text(found, "/state"));
                item
            })
            .collect())
    });
    together(join_all(searches).await)
}

async fn read_gitlab(api: &Api, id: &str) -> Result<Reading, String> {
    let [kind, project, number] = parts(id)?;
    if !GITLAB_KINDS.iter().any(|(known, _)| *known == kind) {
        return Err(format!("'{kind}' cannot be read from GitLab"));
    }
    let path = ["api", "v4", "projects", project, kind, number];
    let notes = [&path[..], &["notes"]].concat();
    let notes = api.url(
        &api.origin,
        &notes,
        &[
            ("sort", "asc"),
            ("activity_filter", "only_comments"),
            ("per_page", COMMENTS),
        ],
    )?;
    let (found, notes) = join(api.get(api.url(&api.origin, &path, &[])?), api.get(notes)).await;
    let found = found?;
    let comments: String = list(&notes.unwrap_or_default(), "")
        .iter()
        .filter(|note| note["system"] != json!(true))
        .map(|note| {
            comment(
                &text(note, "/author/name"),
                &text(note, "/created_at"),
                &text(note, "/body"),
            )
        })
        .collect();
    let title = format!(
        "{} {}",
        text(&found, "/references/full"),
        text(&found, "/title")
    );
    let title = title.trim().to_string();
    let labels = list(&found, "/labels")
        .iter()
        .map(cell)
        .collect::<Vec<_>>()
        .join(", ");
    let facts = facts(&[
        ("State", text(&found, "/state")),
        ("Author", text(&found, "/author/name")),
        ("Assignee", text(&found, "/assignee/name")),
        ("Labels", labels),
        ("Branch", text(&found, "/source_branch")),
    ]);
    let body = format!("# {title}\n\n{facts}\n{}\n", text(&found, "/description"));
    Ok(Reading {
        title,
        url: text(&found, "/web_url"),
        updated_at: some(text(&found, "/updated_at")),
        text: with_comments(body, &comments),
    })
}

// --- GitHub ------------------------------------------------------------------

async fn github(path: String) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || crate::m5_delivery::m5_github_api_get(&path))
        .await
        .map_err(|error| format!("GitHub CLI task failed: {error}"))?
}

fn encoded(query: &str) -> String {
    url::form_urlencoded::byte_serialize(query.as_bytes()).collect()
}

fn github_items(answer: &Value) -> Vec<Item> {
    list(answer, "/items")
        .iter()
        .map(|found| {
            let link = text(found, "/html_url");
            // https://github.com/owner/repo/issues/12
            let id = link.splitn(4, '/').nth(3).unwrap_or_default().to_string();
            let kind = if found.get("pull_request").is_some() {
                "pull request"
            } else {
                "issue"
            };
            let mut item = item(found, id, "/title", kind, link, "/updated_at");
            item.excerpt = some(text(found, "/state"));
            item
        })
        .collect()
}

async fn search_github(query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let searches = ["is:issue", "is:pull-request"].map(|kind| {
        // Without words: what the person is part of.
        let wanted = if query.is_empty() {
            "involves:@me"
        } else {
            query
        };
        let order = if query.is_empty() {
            "&sort=updated"
        } else {
            ""
        };
        let query = encoded(&format!("{wanted} {kind}"));
        github(format!("search/issues?q={query}{order}&per_page={limit}"))
    });
    let answers = join_all(searches).await;
    together(
        answers
            .into_iter()
            .map(|answer| answer.map(|answer| github_items(&answer)))
            .collect(),
    )
}

/// The pieces of `owner/repo/issues/12` or `owner/repo/pull/12`.
fn github_id(id: &str) -> Result<(String, &str), String> {
    let [owner, repository, kind, number] = parts(id)?;
    if !matches!(kind, "issues" | "pull") || !number.bytes().all(|c| c.is_ascii_digit()) {
        return Err(format!("'{id}' is not an id from search_accounts"));
    }
    Ok((
        format!("repos/{owner}/{repository}/issues/{number}"),
        number,
    ))
}

async fn read_github(id: &str) -> Result<Reading, String> {
    let (path, number) = github_id(id)?;
    let (found, comments) = join(
        github(path.clone()),
        github(format!("{path}/comments?per_page={COMMENTS}")),
    )
    .await;
    let found = found?;
    let comments: String = list(&comments.unwrap_or_default(), "")
        .iter()
        .map(|said| {
            comment(
                &text(said, "/user/login"),
                &text(said, "/created_at"),
                &text(said, "/body"),
            )
        })
        .collect();
    let title = format!("#{number} {}", text(&found, "/title"));
    let labels = list(&found, "/labels")
        .iter()
        .map(cell)
        .collect::<Vec<_>>()
        .join(", ");
    let facts = facts(&[
        ("State", text(&found, "/state")),
        ("Author", text(&found, "/user/login")),
        ("Labels", labels),
    ]);
    let body = format!("# {title}\n\n{facts}\n{}\n", text(&found, "/body"));
    Ok(Reading {
        title,
        url: text(&found, "/html_url"),
        updated_at: some(text(&found, "/updated_at")),
        text: with_comments(body, &comments),
    })
}

// --- Notion ------------------------------------------------------------------

const NOTION: &str = "https://api.notion.com";

/// The first version that hands out a page as Markdown.
fn notion_version() -> [(&'static str, String); 1] {
    [("notion-version", "2026-03-11".to_string())]
}

fn notion_title(page: &Value) -> String {
    let properties = page["properties"].as_object();
    let title = properties.and_then(|all| all.values().find(|one| text(one, "/type") == "title"));
    list(title.unwrap_or(&Value::Null), "/title")
        .iter()
        .filter_map(|piece| piece["plain_text"].as_str())
        .collect()
}

async fn search_notion(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let mut body = json!({
        "page_size": limit,
        "filter": { "property": "object", "value": "page" },
    });
    if query.is_empty() {
        body["sort"] = json!({ "timestamp": "last_edited_time", "direction": "descending" });
    } else {
        body["query"] = query.into();
    }
    let url = api.url(NOTION, &["v1", "search"], &[])?;
    let answer = api
        .call(Method::POST, url, &notion_version(), Some(&body))
        .await?;
    Ok(list(&answer, "/results")
        .iter()
        .map(|page| {
            let mut found = item(
                page,
                text(page, "/id"),
                "/none",
                "page",
                text(page, "/url"),
                "/last_edited_time",
            );
            found.title = notion_title(page);
            found
        })
        .collect())
}

async fn read_notion(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let version = notion_version();
    let page = api.url(NOTION, &["v1", "pages", id], &[])?;
    let markdown = api.url(NOTION, &["v1", "pages", id, "markdown"], &[])?;
    let (page, markdown) = join(
        api.call(Method::GET, page, &version, None),
        api.call(Method::GET, markdown, &version, None),
    )
    .await;
    let (page, markdown) = (page?, markdown?);
    let title = notion_title(&page);
    let mut body = format!("# {title}\n\n{}\n", text(&markdown, "/markdown"));
    if markdown["truncated"] == json!(true) {
        body.push_str("\n(Notion left out the end of this page.)\n");
    }
    Ok(Reading {
        title,
        url: text(&page, "/url"),
        updated_at: some(text(&page, "/last_edited_time")),
        text: body,
    })
}

// --- Jira --------------------------------------------------------------------

/// The text of an Atlassian document, a paragraph per line.
fn atlassian_text(node: &Value, out: &mut String) {
    if let Some(text) = node["text"].as_str() {
        out.push_str(text);
    }
    match node["type"].as_str() {
        Some("hardBreak") => out.push('\n'),
        Some("mention" | "emoji") => out.push_str(&text(node, "/attrs/text")),
        Some("inlineCard") => out.push_str(&text(node, "/attrs/url")),
        Some("listItem") => out.push_str("- "),
        _ => {}
    }
    for child in list(node, "/content") {
        atlassian_text(child, out);
    }
    let block = matches!(
        node["type"].as_str(),
        Some("paragraph" | "heading" | "codeBlock" | "tableRow")
    );
    if block && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn from_atlassian(node: &Value) -> String {
    let mut out = String::new();
    atlassian_text(node, &mut out);
    out.trim().to_string()
}

async fn search_jira(api: &Api, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    let limit = limit.to_string();
    let jql = if query.is_empty() {
        "(assignee = currentUser() OR reporter = currentUser()) ORDER BY updated DESC".to_string()
    } else {
        // In a quoted word both of these would end it, and the rest have a
        // meaning for the text search itself.
        let words: String = query
            .chars()
            .map(|c| {
                if "\\\"+-&|!(){}[]^~*?:/".contains(c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            return Ok(Vec::new());
        }
        format!("text ~ \"{words}\" ORDER BY updated DESC")
    };
    let url = api.url(
        &api.origin,
        &["rest", "api", "3", "search", "jql"],
        &[
            ("jql", &jql),
            ("fields", "summary,status,updated"),
            ("maxResults", &limit),
        ],
    )?;
    let answer = api.get(url).await?;
    Ok(list(&answer, "/issues")
        .iter()
        .map(|issue| {
            let key = text(issue, "/key");
            let link = format!("{}/browse/{key}", api.origin);
            let mut found = item(issue, key, "/none", "issue", link, "/fields/updated");
            found.title = format!("{} {}", found.id, text(issue, "/fields/summary"));
            found.excerpt = some(text(issue, "/fields/status/name"));
            found
        })
        .collect())
}

async fn read_jira(api: &Api, id: &str) -> Result<Reading, String> {
    let key = part(id)?;
    let url = api.url(
        &api.origin,
        &["rest", "api", "3", "issue", key],
        &[(
            "fields",
            "summary,description,status,priority,assignee,updated,comment",
        )],
    )?;
    let issue = api.get(url).await?;
    let comments: String = list(&issue, "/fields/comment/comments")
        .iter()
        .map(|said| {
            comment(
                &text(said, "/author/displayName"),
                &text(said, "/created"),
                &from_atlassian(&said["body"]),
            )
        })
        .collect();
    let title = format!("{key} {}", text(&issue, "/fields/summary"));
    let facts = facts(&[
        ("Status", text(&issue, "/fields/status/name")),
        ("Priority", text(&issue, "/fields/priority/name")),
        ("Assignee", text(&issue, "/fields/assignee/displayName")),
    ]);
    let description = from_atlassian(&issue["fields"]["description"]);
    Ok(Reading {
        text: with_comments(format!("# {title}\n\n{facts}\n{description}\n"), &comments),
        title,
        url: format!("{}/browse/{key}", api.origin),
        updated_at: some(text(&issue, "/fields/updated")),
    })
}

// --- Slack -------------------------------------------------------------------

const SLACK: &str = "https://slack.com";

async fn slack(api: &Api, method: &str, parameters: &[(&str, &str)]) -> Result<Value, String> {
    let answer = api
        .get(api.url(SLACK, &["api", method], parameters)?)
        .await?;
    if answer["ok"] != json!(true) {
        return Err(format!(
            "Slack refused the request: {}",
            text(&answer, "/error")
        ));
    }
    Ok(answer)
}

fn slack_link(channel: &str) -> String {
    format!("https://slack.com/archives/{channel}")
}

/// Slack lets a bot search nothing, so this finds channels, and reading one
/// gives its latest messages. The ones whose name or topic does not match come
/// after.
async fn search_slack(api: &Api, query: &str) -> Result<Vec<Item>, String> {
    let answer = slack(
        api,
        "conversations.list",
        &[
            ("types", "public_channel,private_channel"),
            ("exclude_archived", "true"),
            ("limit", "500"),
        ],
    )
    .await?;
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let mut channels: Vec<(usize, Item)> = list(&answer, "/channels")
        .iter()
        // The bot reads only where it was invited.
        .filter(|channel| channel["is_member"] == json!(true))
        .map(|channel| {
            let id = text(channel, "/id");
            let link = slack_link(&id);
            let mut found = item(channel, id, "/name", "channel", link, "/none");
            let about = format!(
                "{} {}",
                text(channel, "/topic/value"),
                text(channel, "/purpose/value")
            );
            let everything = format!("{} {about}", found.title).to_lowercase();
            found.title = format!("#{}", found.title);
            found.excerpt = some(about.trim().chars().take(200).collect());
            (
                words
                    .iter()
                    .filter(|word| everything.contains(*word))
                    .count(),
                found,
            )
        })
        .collect();
    channels.sort_by_key(|(matches, _)| std::cmp::Reverse(*matches));
    Ok(channels.into_iter().map(|(_, channel)| channel).collect())
}

async fn read_slack(api: &Api, id: &str) -> Result<Reading, String> {
    let id = part(id)?;
    let info = [("channel", id)];
    let latest = [("channel", id), ("limit", "100")];
    let (channel, history) = join(
        slack(api, "conversations.info", &info),
        slack(api, "conversations.history", &latest),
    )
    .await;
    let history = history?;
    let name = channel
        .map(|channel| text(&channel, "/channel/name"))
        .unwrap_or_default();
    let title = if name.is_empty() {
        id.to_string()
    } else {
        format!("#{name}")
    };
    let moment = |message: &Value| {
        text(message, "/ts")
            .parse::<f64>()
            .ok()
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
    };
    let messages: String = list(&history, "/messages")
        .iter()
        // Newest first is how they come.
        .rev()
        .filter(|message| !text(message, "/text").is_empty())
        .map(|message| {
            let who = some(text(message, "/username"))
                .or_else(|| {
                    some(format!("<@{}>", text(message, "/user"))).filter(|who| who != "<@>")
                })
                .unwrap_or_else(|| "Someone".to_string());
            let when = moment(message)
                .map(|when| when.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default();
            format!("**{who}** ({when}): {}\n", text(message, "/text"))
        })
        .collect();
    Ok(Reading {
        text: format!("# {title}, the latest messages\n\n{messages}"),
        title,
        url: slack_link(id),
        updated_at: list(&history, "/messages")
            .first()
            .and_then(moment)
            .map(|when| when.to_rfc3339()),
    })
}
