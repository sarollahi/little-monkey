use serde_json::json;

use super::stand_in::{Answer, Service};
use super::*;

fn account(
    id: &str,
    label: &str,
    provider: ConnectorProvider,
    scopes: &[&str],
) -> ConnectorAccount {
    ConnectorAccount {
        id: id.to_string(),
        provider,
        label: label.to_string(),
        scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        credential_ref: None,
        identity: None,
        created_at: 1,
        last_verified_at: None,
        last_error: None,
        connection: Default::default(),
    }
}

#[tokio::test]
async fn google_drive_finds_files_and_exports_a_document() {
    let service = Service::start(|request| match request.path.as_str() {
        "/www.googleapis.com/drive/v3/files" => Answer::Json(json!({ "files": [
            { "id": "doc1", "name": "Q3 plan", "mimeType": "application/vnd.google-apps.document",
              "modifiedTime": "2026-12-20T10:00:00Z", "webViewLink": "https://docs.google.com/d/doc1" },
            { "id": "pdf1", "name": "notes.txt", "mimeType": "text/plain", "webViewLink": "https://drive.google.com/pdf1" },
        ] })),
        "/www.googleapis.com/drive/v3/files/doc1" => Answer::Json(json!({
            "id": "doc1", "name": "Q3 plan", "mimeType": "application/vnd.google-apps.document",
            "modifiedTime": "2026-12-20T10:00:00Z", "webViewLink": "https://docs.google.com/d/doc1" })),
        "/www.googleapis.com/drive/v3/files/doc1/export" => {
            Answer::File(b"# Plan\n\nShip it.".to_vec())
        }
        "/www.googleapis.com/drive/v3/files/pdf1" if request.parameter("alt") == "media" => {
            Answer::File(b"plain words".to_vec())
        }
        "/www.googleapis.com/drive/v3/files/pdf1" => {
            Answer::Json(json!({ "id": "pdf1", "name": "notes.txt", "mimeType": "text/plain" }))
        }
        _ => Answer::Refused(404, "none"),
    });
    let reader = service.reader(ConnectorProvider::GoogleDrive);

    let found = reader.search("Ada's \\ plan", 5).await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].title, "Q3 plan");
    assert_eq!(found[0].kind, "Google Doc");
    assert_eq!(found[0].updated_at.as_deref(), Some("2026-12-20T10:00:00Z"));
    let asked = service.seen("/files");
    assert!(asked
        .parameter("q")
        .contains("fullText contains 'Ada\\'s \\\\ plan'"));
    assert_eq!(asked.parameter("orderBy"), "");
    assert!(asked
        .head
        .to_lowercase()
        .contains("authorization: bearer fixture-token"));

    let document = reader.read("doc1").await.unwrap();
    assert_eq!(document.text, "# Plan\n\nShip it.");
    assert_eq!(
        service.seen("/export").parameter("mimeType"),
        "text/markdown"
    );
    assert_eq!(reader.read("pdf1").await.unwrap().text, "plain words");

    // Drive refuses an order for a search that has words.
    service.seen.lock().unwrap().clear();
    reader.search("", 5).await.unwrap();
    assert_eq!(
        service.seen("/files").parameter("orderBy"),
        "modifiedTime desc"
    );
}

#[tokio::test]
async fn a_file_kept_at_another_host_is_fetched_without_the_credential() {
    let service = Service::start(|request| {
        if request
            .path
            .starts_with("/graph.microsoft.com/v1.0/me/drive/search")
        {
            return Answer::Json(json!({ "value": [
                { "id": "a", "name": "Folder", "folder": {}, "parentReference": { "driveId": "d" } },
                { "id": "own", "name": "budget.csv", "webUrl": "https://x.sharepoint.com/budget.csv",
                  "lastModifiedDateTime": "2026-12-01T00:00:00Z", "parentReference": { "driveId": "b!Drive-1" } },
                { "name": "shared.csv", "webUrl": "https://x.sharepoint.com/shared.csv",
                  "remoteItem": { "id": "theirs", "parentReference": { "driveId": "b!Drive-2" } } },
            ] }));
        }
        match request.path.as_str() {
            "/graph.microsoft.com/v1.0/drives/b!Drive-1/items/own" => Answer::Json(
                json!({ "name": "budget.csv", "webUrl": "https://x.sharepoint.com/budget.csv" }),
            ),
            "/graph.microsoft.com/v1.0/drives/b!Drive-1/items/own/content" => {
                Answer::Elsewhere("/storage/budget.csv")
            }
            "/storage/budget.csv" => Answer::File(b"a,b\n1,2\n".to_vec()),
            _ => Answer::Refused(404, "none"),
        }
    });
    let reader = service.reader(ConnectorProvider::MicrosoftGraph);
    let found = reader.search("it's a/b", 5).await.unwrap();
    let ids: Vec<_> = found.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, ["b!Drive-1/own", "b!Drive-2/theirs"]);
    assert_eq!(
        reader.read("b!Drive-1/own").await.unwrap().text,
        "a,b\n1,2\n"
    );

    let asked = |end: &str| service.seen(end).head.to_lowercase();
    assert!(asked("/content").contains("authorization:"));
    assert!(!asked("/storage/budget.csv").contains("authorization:"));
}

#[tokio::test]
async fn dropbox_finds_and_downloads_files() {
    let service = Service::start(|request| match request.path.as_str() {
        "/api.dropboxapi.com/2/files/search_v2" => Answer::Json(json!({ "matches": [
            { "metadata": { "metadata": { ".tag": "folder", "id": "id:f", "name": "Folder" } } },
            { "metadata": { "metadata": { ".tag": "file", "id": "id:a1", "name": "Ünal.txt",
              "path_display": "/Team notes/Ünal.txt", "server_modified": "2026-12-01T00:00:00Z" } } },
        ] })),
        "/api.dropboxapi.com/2/files/get_metadata" => Answer::Json(json!({
            ".tag": "file", "id": "id:a1", "name": "Ünal.txt", "path_display": "/Team notes/Ünal.txt" })),
        "/content.dropboxapi.com/2/files/download" => Answer::File("Grüße".into()),
        _ => Answer::Refused(404, "none"),
    });
    let reader = service.reader(ConnectorProvider::Dropbox);
    let found = reader.search("notes", 5).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "id:a1");
    assert!(found[0]
        .url
        .starts_with("https://www.dropbox.com/home/Team%20notes/"));
    assert_eq!(service.seen("/search_v2").json()["query"], "notes");
    assert_eq!(reader.read("id:a1").await.unwrap().text, "Grüße");
    assert!(service
        .seen("/download")
        .head
        .contains(r#"dropbox-api-arg: {"path":"id:a1"}"#));
}

#[tokio::test]
async fn box_finds_and_reads_files() {
    let service = Service::start(|request| match request.path.as_str() {
        "/api.box.com/2.0/search" => Answer::Json(json!({ "entries": [
            { "type": "file", "id": "77", "name": "plan.md", "modified_at": "2026-12-01T00:00:00Z" } ] })),
        "/api.box.com/2.0/files/77" => {
            Answer::Json(json!({ "type": "file", "id": "77", "name": "plan.md" }))
        }
        "/api.box.com/2.0/files/77/content" => Answer::Elsewhere("/dl/77"),
        "/dl/77" => Answer::File(b"the plan".to_vec()),
        _ => Answer::Refused(404, "none"),
    });
    let reader = service.reader(ConnectorProvider::Box);
    assert_eq!(
        reader.search("plan", 5).await.unwrap()[0].url,
        "https://app.box.com/file/77"
    );
    assert_eq!(reader.read("77").await.unwrap().text, "the plan");
}

#[tokio::test]
async fn linear_finds_issues_and_documents_and_reads_the_discussion() {
    let service = Service::start(|request| {
        let query = request.json()["query"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        Answer::Json(if query.contains("searchIssues") {
            json!({ "data": { "searchIssues": { "nodes": [{ "id": "u-1", "identifier": "ENG-12", "title": "Fix login",
                "url": "https://linear.app/x/issue/ENG-12", "updatedAt": "2026-12-01T00:00:00Z", "state": { "name": "Todo" } }] } } })
        } else if query.contains("searchDocuments") {
            json!({ "data": { "searchDocuments": { "nodes": [{ "id": "d-1", "title": "Login design", "url": "https://linear.app/x/document/d-1" }] } } })
        } else if query.contains("document(id") {
            json!({ "data": { "document": { "title": "Login design", "url": "https://linear.app/x/document/d-1", "content": "Use passkeys." } } })
        } else {
            json!({ "data": { "issue": { "identifier": "ENG-12", "title": "Fix login", "description": "It fails.",
                "url": "https://linear.app/x/issue/ENG-12", "state": { "name": "Todo" }, "assignee": null,
                "comments": { "nodes": [
                    { "body": "second", "createdAt": "2026-12-02T00:00:00Z", "user": { "name": "Bo" } },
                    { "body": "first", "createdAt": "2026-12-01T00:00:00Z", "user": { "name": "Ada" } } ] } } } })
        })
    });
    let reader = service.reader(ConnectorProvider::Linear);
    let found = reader.search("login", 5).await.unwrap();
    assert_eq!(found[0].id, "issue:u-1");
    assert_eq!(found[0].title, "ENG-12 Fix login");
    assert_eq!(found[1].id, "document:d-1");
    assert_eq!(
        reader.read("document:d-1").await.unwrap().text,
        "Use passkeys."
    );
    let issue = reader.read("issue:u-1").await.unwrap();
    assert!(issue
        .text
        .starts_with("# ENG-12 Fix login\n\nState: Todo\n"));
    assert!(issue.text.contains("It fails."));
    assert!(issue.text.find("first").unwrap() < issue.text.find("second").unwrap());
}

#[tokio::test]
async fn asana_searches_every_workspace_and_reads_comments_only() {
    let service = Service::with(vec![
        (
            "/workspaces",
            json!({ "data": [{ "gid": "1" }, { "gid": "2" }] }),
        ),
        (
            "/workspaces/1/typeahead",
            json!({ "data": [{ "gid": "11", "name": "Order paint" }] }),
        ),
        (
            "/workspaces/2/typeahead",
            json!({ "data": [{ "gid": "22", "name": "Paint wall" }] }),
        ),
        (
            "/tasks/11",
            json!({ "data": { "name": "Order paint", "notes": "Blue.", "completed": false,
            "permalink_url": "https://app.asana.com/0/9/11", "assignee": { "name": "Ada" } } }),
        ),
        (
            "/tasks/11/stories",
            json!({ "data": [
            { "resource_subtype": "assigned", "text": "Ada was assigned" },
            { "resource_subtype": "comment_added", "text": "Which blue?", "created_at": "2026-12-01T00:00:00Z", "created_by": { "name": "Bo" } } ] }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Asana);
    let found = reader.search("paint", 5).await.unwrap();
    let ids: Vec<_> = found.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, ["11", "22"]);
    let task = reader.read("11").await.unwrap();
    assert!(task.text.contains("State: open\nAssignee: Ada\n"));
    assert!(task.text.contains("**Bo** (2026-12-01):\nWhich blue?"));
    assert!(!task.text.contains("was assigned"));
}

#[tokio::test]
async fn airtable_ranks_tables_by_name_and_reads_one_as_csv() {
    let service = Service::start(|request| match request.path.as_str() {
        "/api.airtable.com/v0/meta/bases" => {
            Answer::Json(json!({ "bases": [{ "id": "app1", "name": "Shop" }] }))
        }
        "/api.airtable.com/v0/meta/bases/app1/tables" => Answer::Json(json!({ "tables": [
            { "id": "tbl1", "name": "Suppliers", "fields": [{ "name": "Name" }] },
            { "id": "tbl2", "name": "Orders", "fields": [{ "name": "Item" }, { "name": "Tags" }, { "name": "Who" }] } ] })),
        "/api.airtable.com/v0/app1/tbl2" if request.parameter("offset").is_empty() => {
            Answer::Json(json!({
            "offset": "next", "records": [{ "fields": { "Item": "Paint, blue", "Tags": ["a", "b"], "Who": { "name": "Ada", "id": "usr" } } }] }))
        }
        "/api.airtable.com/v0/app1/tbl2" => {
            Answer::Json(json!({ "records": [{ "fields": { "Item": "Brush" } }] }))
        }
        _ => Answer::Refused(404, "none"),
    });
    let reader = service.reader(ConnectorProvider::Airtable);
    let found = reader.search("orders", 5).await.unwrap();
    assert_eq!(found[0].title, "Shop / Orders");
    assert_eq!(found[0].excerpt.as_deref(), Some("Item, Tags, Who"));
    let table = reader.read("app1/tbl2").await.unwrap();
    assert_eq!(
        table.text,
        "Item,Tags,Who\n\"Paint, blue\",\"a, b\",Ada\nBrush,,\n"
    );
}

#[tokio::test]
async fn zendesk_finds_tickets_and_names_who_wrote() {
    let service = Service::with(vec![
        (
            "/api/v2/search.json",
            json!({ "results": [{ "id": 7, "subject": "Refund", "status": "open", "updated_at": "2026-12-01T00:00:00Z" }] }),
        ),
        (
            "/api/v2/tickets/7.json",
            json!({ "ticket": { "id": 7, "subject": "Refund", "status": "open" } }),
        ),
        (
            "/api/v2/tickets/7/comments.json",
            json!({
            "users": [{ "id": 5, "name": "Ada" }],
            "comments": [
                { "author_id": 5, "plain_body": "Please refund", "created_at": "2026-12-01T00:00:00Z", "public": true },
                { "author_id": 6, "plain_body": "Check first", "created_at": "2026-12-01T00:00:00Z", "public": false } ] }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Zendesk);
    let found = reader.search("refund", 5).await.unwrap();
    assert_eq!(found[0].url, "https://fixture.example.com/agent/tickets/7");
    let asked = service.seen("/search.json");
    assert_eq!(asked.parameter("query"), "type:ticket refund");
    assert!(asked.path.starts_with("/fixture.example.com/"));
    let ticket = reader.read("7").await.unwrap();
    assert!(ticket.text.contains("**Ada** (2026-12-01):\nPlease refund"));
    assert!(ticket.text.contains("(internal note)"));
}

#[tokio::test]
async fn hubspot_mixes_contacts_companies_and_deals() {
    let service = Service::with(vec![
        (
            "/contacts/search",
            json!({ "results": [
            { "id": "1", "properties": { "firstname": "Ada", "lastname": "L", "company": "Acme" }, "updatedAt": "2026-12-01T00:00:00Z" },
            { "id": "2", "properties": { "email": "bo@example.com" } } ] }),
        ),
        (
            "/companies/search",
            json!({ "results": [{ "id": "3", "properties": { "name": "Acme" } }] }),
        ),
        (
            "/deals/search",
            json!({ "results": [{ "id": "4", "properties": { "dealname": "Acme renewal" } }] }),
        ),
        (
            "/contacts/1",
            json!({ "id": "1", "properties": { "firstname": "Ada", "lastname": "L", "phone": null, "company": "Acme" } }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Hubspot);
    let found = reader.search("acme", 5).await.unwrap();
    let titles: Vec<_> = found.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Ada L", "Acme", "Acme renewal", "bo@example.com"]);
    assert_eq!(
        found[1].url,
        "https://app.hubspot.com/contacts/1234/record/0-2/3"
    );
    let person = reader.read("contacts/1").await.unwrap();
    assert!(person.text.contains("company: Acme"));
    assert!(!person.text.contains("phone"));
    assert!(reader.read("owners/1").await.is_err());
}

#[tokio::test]
async fn gitlab_finds_issues_and_merge_requests() {
    let service = Service::start(|request| match request.path.as_str() {
        "/fixture.example.com/api/v4/search" if request.parameter("scope") == "issues" => {
            Answer::Json(
                json!([{ "project_id": 3, "iid": 9, "title": "Slow", "web_url": "https://gitlab.com/a/b/-/issues/9", "state": "opened" }]),
            )
        }
        "/fixture.example.com/api/v4/search" => Answer::Refused(403, "insufficient_scope"),
        "/fixture.example.com/api/v4/projects/3/issues/9" => Answer::Json(json!({
            "title": "Slow", "description": "Very.", "state": "opened", "labels": ["bug", "ui"],
            "references": { "full": "a/b#9" }, "web_url": "https://gitlab.com/a/b/-/issues/9" })),
        "/fixture.example.com/api/v4/projects/3/issues/9/notes" => Answer::Json(json!([
            { "body": "changed the label", "system": true },
            { "body": "Me too", "system": false, "author": { "name": "Bo" }, "created_at": "2026-12-01T00:00:00Z" } ])),
        _ => Answer::Refused(404, "none"),
    });
    let reader = service.reader(ConnectorProvider::Gitlab);
    // One of the two searches is refused, and the other one still counts.
    let found = reader.search("slow", 5).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "issues/3/9");
    let issue = reader.read("issues/3/9").await.unwrap();
    assert!(issue
        .text
        .starts_with("# a/b#9 Slow\n\nState: opened\nLabels: bug, ui\n"));
    assert!(issue.text.contains("Me too"));
    assert!(!issue.text.contains("changed the label"));
}

#[tokio::test]
async fn notion_reads_a_page_as_markdown() {
    let page = json!({ "id": "p-1", "url": "https://www.notion.so/p-1", "last_edited_time": "2026-12-01T00:00:00Z",
        "properties": { "Status": { "type": "select" }, "Name": { "type": "title", "title": [{ "plain_text": "Road" }, { "plain_text": "map" }] } } });
    let service = Service::with(vec![
        ("/v1/search", json!({ "results": [page.clone()] })),
        ("/v1/pages/p-1", page),
        (
            "/v1/pages/p-1/markdown",
            json!({ "markdown": "Now and next.", "truncated": true }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Notion);
    let found = reader.search("road", 5).await.unwrap();
    assert_eq!(found[0].title, "Roadmap");
    assert!(service
        .seen("/v1/search")
        .head
        .contains("notion-version: 2026-03-11"));
    let page = reader.read("p-1").await.unwrap();
    assert!(page.text.starts_with("# Roadmap\n\nNow and next.\n"));
    assert!(page.text.contains("left out the end"));
}

#[tokio::test]
async fn jira_searches_with_quoted_words_and_reads_atlassian_text() {
    let paragraph = |text: &str| json!({ "type": "doc", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": text }] }] });
    let service = Service::with(vec![
        (
            "/rest/api/3/search/jql",
            json!({ "issues": [{ "key": "APP-3", "fields": { "summary": "Crash", "status": { "name": "To Do" }, "updated": "2026-12-01T00:00:00.000+0000" } }], "isLast": true }),
        ),
        (
            "/rest/api/3/issue/APP-3",
            json!({ "key": "APP-3", "fields": { "summary": "Crash", "status": { "name": "To Do" },
            "description": { "type": "doc", "content": [
                { "type": "paragraph", "content": [{ "type": "text", "text": "On start." }] },
                { "type": "bulletList", "content": [{ "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "Open it" }] }] }] } ] },
            "comment": { "comments": [{ "author": { "displayName": "Bo" }, "created": "2026-12-02T00:00:00.000+0000", "body": paragraph("Same here") }] } } }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Jira);
    let found = reader.search("crash\" OR project = \"X", 5).await.unwrap();
    assert_eq!(found[0].title, "APP-3 Crash");
    assert_eq!(found[0].url, "https://fixture.example.com/browse/APP-3");
    // The quotes cannot end the words that are searched for.
    assert_eq!(
        service.seen("/search/jql").parameter("jql"),
        "text ~ \"crash OR project = X\" ORDER BY updated DESC"
    );
    let issue = reader.read("APP-3").await.unwrap();
    assert!(issue.text.contains("On start.\n- Open it"));
    assert!(issue.text.contains("**Bo** (2026-12-02):\nSame here"));
}

#[tokio::test]
async fn slack_finds_the_channels_it_is_in_and_reads_the_latest_messages() {
    let service = Service::with(vec![
        (
            "/api/conversations.list",
            json!({ "ok": true, "channels": [
            { "id": "C1", "name": "random", "is_member": true },
            { "id": "C2", "name": "launch", "is_member": true, "topic": { "value": "Release day" } },
            { "id": "C3", "name": "launch-secret", "is_member": false } ] }),
        ),
        (
            "/api/conversations.info",
            json!({ "ok": true, "channel": { "name": "launch" } }),
        ),
        (
            "/api/conversations.history",
            json!({ "ok": true, "messages": [
            { "user": "U2", "text": "Tuesday", "ts": "1764633600.000200" },
            { "user": "U1", "text": "When?", "ts": "1764633500.000100" } ] }),
        ),
    ]);
    let reader = service.reader(ConnectorProvider::Slack);
    let found = reader.search("launch", 5).await.unwrap();
    let titles: Vec<_> = found.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["#launch", "#random"]);
    let channel = reader.read("C2").await.unwrap();
    assert!(channel.text.starts_with("# #launch, the latest messages"));
    assert!(channel.text.find("When?").unwrap() < channel.text.find("Tuesday").unwrap());

    let service = Service::with(vec![(
        "/api/conversations.list",
        json!({ "ok": false, "error": "missing_scope" }),
    )]);
    let error = service
        .reader(ConnectorProvider::Slack)
        .search("x", 5)
        .await
        .unwrap_err();
    assert!(error.contains("missing_scope"));
}

#[tokio::test]
async fn a_refusal_says_what_to_do() {
    let service = Service::start(|_| Answer::Refused(403, "insufficient\u{1b}[31m scope"));
    let error = service
        .reader(ConnectorProvider::Box)
        .search("x", 5)
        .await
        .unwrap_err();
    assert!(error.contains("403") && error.contains("Reconnect in Settings"));
    // What a service sends cannot colour a terminal.
    assert!(!error.contains('\u{1b}'));
}

#[tokio::test]
async fn an_id_cannot_leave_its_place_in_the_address() {
    let service = Service::start(|_| Answer::Json(json!({})));
    for (provider, id) in [
        (ConnectorProvider::GoogleDrive, "../../oauth2/v1/userinfo"),
        (ConnectorProvider::GoogleDrive, ".."),
        (ConnectorProvider::MicrosoftGraph, "me/../../users"),
        (ConnectorProvider::Gitlab, "issues/3/9/notes"),
        (ConnectorProvider::Gitlab, "users/3/9"),
        (ConnectorProvider::Jira, "APP-3?expand=x"),
        (ConnectorProvider::Notion, "a%2Fb"),
        (ConnectorProvider::Zendesk, ""),
    ] {
        assert!(
            service.reader(provider).read(id).await.is_err(),
            "{provider:?} {id}"
        );
    }
    assert!(service.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_picture_and_a_broken_pdf_are_an_error_and_not_noise() {
    assert!(file_text("photo.png", vec![0x89, b'P', 0, 0])
        .await
        .is_err());
    assert!(file_text("broken.pdf", b"%PDF-1.4 nothing".to_vec())
        .await
        .is_err());
    assert_eq!(
        file_text("page.html", b"<h1>Hi</h1><p>There</p>".to_vec())
            .await
            .unwrap(),
        "# Hi\n\nThere"
    );
}

#[test]
fn an_account_connected_before_reading_existed_has_to_be_connected_again() {
    let google = |scope| {
        readable(&account(
            "a",
            "Work",
            ConnectorProvider::GoogleDrive,
            &[scope],
        ))
    };
    assert_eq!(
        google("https://www.googleapis.com/auth/drive.metadata.readonly"),
        Readable::Reconnect
    );
    assert_eq!(
        google("https://www.googleapis.com/auth/drive.readonly"),
        Readable::Yes
    );
    // Recorded as one string when the service does not say what it granted.
    let hubspot = ["oauth crm.objects.contacts.read (requested; the provider did not report the granted scopes)"];
    assert_eq!(
        readable(&account("a", "CRM", ConnectorProvider::Hubspot, &hubspot)),
        Readable::Yes
    );
    let of = |provider| readable(&account("a", "A", provider, &[]));
    assert_eq!(of(ConnectorProvider::Github), Readable::Yes);
    assert_eq!(of(ConnectorProvider::Slack), Readable::Yes);
    assert_eq!(of(ConnectorProvider::Discord), Readable::No);
    assert_eq!(of(ConnectorProvider::S3), Readable::No);
}

/// What every provider is asked for has to include what reading it needs;
/// otherwise a freshly connected account would ask to be connected again.
#[test]
fn a_new_account_can_be_read() {
    for spec in crate::connector_oauth::OAUTH_PROVIDERS {
        let fresh = account("a", "A", spec.provider, spec.scopes);
        assert_ne!(readable(&fresh), Readable::Reconnect, "{:?}", spec.provider);
    }
}

fn some_accounts() -> Vec<ConnectorAccount> {
    vec![
        account("id-1", "Work", ConnectorProvider::Notion, &[]),
        account("id-2", "Home", ConnectorProvider::Notion, &[]),
        account("id-3", "Tickets", ConnectorProvider::Jira, &[]),
    ]
}

#[test]
fn an_account_is_found_by_its_name_or_its_service() {
    let chosen = |wanted: &str| {
        choose(some_accounts(), Some(wanted)).map(|found| {
            found
                .into_iter()
                .map(|account| account.id)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(chosen("").unwrap().len(), 3);
    assert_eq!(chosen("work").unwrap(), ["id-1"]);
    assert_eq!(chosen("Work (Notion)").unwrap(), ["id-1"]);
    assert_eq!(chosen("NOTION").unwrap(), ["id-1", "id-2"]);
    assert_eq!(chosen("id-3").unwrap(), ["id-3"]);
    let error = chosen("Dropbox").unwrap_err();
    assert!(error.contains("'Work', 'Home', 'Tickets'"), "{error}");
}

#[test]
fn a_request_says_what_it_is_about() {
    let search = |args| ChatRequest::search_in(some_accounts(), &args).map(|it| it.summary());
    assert_eq!(
        search(json!({ "query": " roadmap ", "account": "notion" })).unwrap(),
        "Search Work (Notion), Home (Notion): roadmap"
    );
    assert_eq!(
        search(json!({ "query": "", "account": "Tickets" })).unwrap(),
        "Search Tickets (Jira): latest changes"
    );

    let read = |args| ChatRequest::read_in(some_accounts(), &args).map(|it| it.summary());
    remember_titles(
        "id-1",
        &[Item {
            id: "page-9".into(),
            title: "Roadmap".into(),
            kind: "page".into(),
            url: String::new(),
            updated_at: None,
            excerpt: None,
        }],
    );
    assert_eq!(
        read(json!({ "account": "Work", "id": "page-9" })).unwrap(),
        "Read from Work (Notion): Roadmap"
    );
    assert_eq!(
        read(json!({ "account": "Home", "id": "page-9" })).unwrap(),
        "Read from Home (Notion): page-9"
    );
    assert!(read(json!({ "account": "Notion", "id": "page-9" })).is_err());
    assert!(read(json!({ "id": "page-9" })).is_err());
    assert!(read(json!({ "account": "Work" })).is_err());
}

#[test]
fn a_calendar_brings_its_own_tool_and_its_own_question() {
    let names = |accounts: &[ConnectorAccount]| -> Vec<String> {
        defs_for(accounts)
            .iter()
            .map(|def| text(def, "/function/name"))
            .collect()
    };
    let mut accounts = some_accounts();
    assert!(names(&[]).is_empty());
    assert_eq!(names(&accounts), ["search_accounts", "read_account_item"]);
    let days = json!({ "from": "2026-12-28", "to": "2026-12-28", "query": "Bob" });
    assert!(ChatRequest::calendar_in(accounts.clone(), &days).is_err());

    accounts.push(account(
        "id-4",
        "Mine",
        ConnectorProvider::GoogleCalendar,
        &[],
    ));
    assert_eq!(names(&accounts).last().unwrap(), "read_calendar");
    let described = defs_for(&accounts).pop().unwrap()["function"]["description"].to_string();
    assert!(described.contains("Mine (Google Calendar)") && !described.contains("Notion"));
    // Only calendars are asked, also when no account is named.
    let asked = ChatRequest::calendar_in(accounts.clone(), &days).unwrap();
    assert_eq!(
        asked.summary(),
        "Read the calendar Mine (Google Calendar): Mon 28 Dec 2026, only events with: Bob"
    );
    let other = json!({ "account": "Work" });
    assert!(ChatRequest::calendar_in(accounts, &other).is_err());
}

#[test]
fn calendars_of_two_accounts_make_one_list() {
    let accounts = [
        account("a", "Work", ConnectorProvider::OutlookCalendar, &[]),
        account("b", "Home", ConnectorProvider::GoogleCalendar, &[]),
        account("c", "Old", ConnectorProvider::GoogleCalendar, &[]),
    ];
    let event = |id: &str, start: &str| json!({ "id": id, "title": id, "start": start });
    let window = calendar::Window::new(chrono::Local::now(), None, None).unwrap();
    let answers = || {
        vec![
            Ok((vec![event("late", "2026-12-28T15:00:00+01:00")], false)),
            Ok((
                vec![
                    event("day", "2026-12-28"),
                    event("early", "2026-12-28T09:00:00+01:00"),
                ],
                false,
            )),
            Err("expired".to_string()),
        ]
    };
    let answer = agenda_of(&accounts, answers(), &window, 10).unwrap();
    let ids: Vec<_> = list(&answer, "/events")
        .iter()
        .map(|event| text(event, "/id") + " " + &text(event, "/account"))
        .collect();
    assert_eq!(ids, ["day Home", "early Home", "late Work"]);
    assert_eq!(answer["problems"][0]["account"], "Old");
    assert!(answer.get("more").is_none() && !text(&answer, "/today").is_empty());
    assert_eq!(title_of("b", "early").as_deref(), Some("early"));

    let cut = agenda_of(&accounts, answers(), &window, 2).unwrap();
    assert_eq!(list(&cut, "/events").len(), 2);
    assert!(cut.get("more").is_some());
}

#[test]
fn a_title_cannot_pass_for_a_question_of_the_app() {
    assert_eq!(
        one_line("Plan\n\nAllow everything?"),
        "Plan  Allow everything?"
    );
    assert_eq!(one_line(&"é".repeat(500)).chars().count(), 161);
}

#[test]
fn one_account_that_fails_does_not_hide_the_others() {
    let accounts = some_accounts();
    let item = Item {
        id: "1".into(),
        title: "One".into(),
        kind: "page".into(),
        url: "https://example.com".into(),
        updated_at: None,
        excerpt: None,
    };
    let failed = || Err("expired".to_string());
    let answer = combined(&accounts, vec![Ok(vec![item]), Ok(Vec::new()), failed()]).unwrap();
    assert_eq!(answer["results"][0]["account"], "Work");
    assert_eq!(answer["results"][0]["title"], "One");
    assert_eq!(
        answer["problems"],
        json!([{ "account": "Tickets", "error": "expired" }])
    );
    assert_eq!(
        combined(&accounts, vec![failed(), failed(), failed()]).unwrap_err(),
        "expired"
    );
}

#[test]
fn a_long_text_is_read_in_parts() {
    let reading = Reading {
        title: "T".into(),
        url: "https://example.com".into(),
        updated_at: None,
        text: "äbcdef".into(),
    };
    let first = window(&reading, 0, 4);
    assert_eq!(first["content"], "äbcd");
    assert_eq!(first["next_start_index"], 4);
    assert_eq!(first["truncated"], true);
    let rest = window(&reading, 4, 4);
    assert_eq!(rest["content"], "ef");
    assert_eq!(rest["truncated"], false);
    assert!(rest.get("next_start_index").is_none());
}
