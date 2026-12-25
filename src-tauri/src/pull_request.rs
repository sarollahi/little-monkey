//! The pull request of the branch that is checked out in the open workspace,
//! for the bar above the composer.
//!
//! Reads go through the user's own `gh`. Merging is the only write: the user
//! clicks it and confirms it, so like [`crate::git::git_commit`] it is not
//! routed through `permissions.rs`, and no agent tool reaches it.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::{workspace, AppState};

/// Longer than any answer GitHub gives, short enough that a dead connection
/// does not hold up the next look.
const GH_TIMEOUT: Duration = Duration::from_secs(30);

const PR_FIELDS: &str = "number,title,url,state,isDraft,baseRefName,headRefName,headRefOid,\
mergeable,mergeStateStatus,reviewDecision,statusCheckRollup";

const THREADS_QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){\
repository(owner:$owner,name:$name){pullRequest(number:$number){\
reviewThreads(first:100){nodes{isResolved}}}}}";

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    pub is_draft: bool,
    pub base: String,
    pub head: String,
    pub head_commit: String,
    pub has_conflicts: bool,
    /// GitHub's own verdict on whether the merge button would work.
    pub can_merge: bool,
    /// `APPROVED`, `CHANGES_REQUESTED`, `REVIEW_REQUIRED`, or empty.
    pub review_decision: String,
    pub checks: Checks,
    /// Not counted past the first 100 threads; `None` if GitHub did not say.
    pub unresolved_threads: Option<usize>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Checks {
    pub passed: usize,
    pub failed: usize,
    pub pending: usize,
    pub cancelled: usize,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// A rollup mixes check runs (`status` + `conclusion`) with commit statuses
/// (`state`). Skipped and neutral ones are left out.
fn count_checks(rollup: &Value) -> Checks {
    let mut checks = Checks::default();
    for check in rollup.as_array().into_iter().flatten() {
        let status = check["status"].as_str();
        let outcome = match status {
            Some("COMPLETED") => check["conclusion"].as_str(),
            Some(_) => Some("PENDING"),
            None => check["state"].as_str(),
        };
        match outcome.unwrap_or_default() {
            "SUCCESS" => checks.passed += 1,
            "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED" => {
                checks.failed += 1
            }
            "PENDING" | "EXPECTED" => checks.pending += 1,
            "CANCELLED" => checks.cancelled += 1,
            _ => {}
        }
    }
    checks
}

fn parse_pull_request(value: &Value) -> Option<PullRequest> {
    Some(PullRequest {
        number: value["number"].as_u64()?,
        title: text(value, "title"),
        url: text(value, "url"),
        state: text(value, "state"),
        is_draft: value["isDraft"].as_bool().unwrap_or(false),
        base: text(value, "baseRefName"),
        head: text(value, "headRefName"),
        head_commit: text(value, "headRefOid"),
        has_conflicts: value["mergeable"] == "CONFLICTING",
        can_merge: matches!(
            value["mergeStateStatus"].as_str(),
            Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE")
        ),
        review_decision: text(value, "reviewDecision"),
        checks: count_checks(&value["statusCheckRollup"]),
        unresolved_threads: None,
    })
}

/// `owner`, `name` and number out of a pull request's address on github.com.
fn parse_url(url: &str) -> Option<(&str, &str, u64)> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !plain(owner) || !plain(name) || parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((owner, name, number))
}

fn count_unresolved(answer: &Value) -> Option<usize> {
    let threads = &answer["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"];
    Some(
        threads
            .as_array()?
            .iter()
            .filter(|thread| thread["isResolved"] == false)
            .count(),
    )
}

async fn run(program: &str, root: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    // This runs again and again: no console window flashing up each time.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(GH_TIMEOUT, command.output())
        .await
        .map_err(|_| format!("{program} did not answer in time"))?
        .map_err(|error| format!("Failed to run {program}: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

async fn run_json(root: &Path, args: &[&str]) -> Result<Value, String> {
    serde_json::from_str(&run("gh", root, args).await?)
        .map_err(|error| format!("Unexpected answer from gh: {error}"))
}

/// The pull request of the current branch, or `None` when there is none, or
/// the workspace is not a checkout of a repository on GitHub.
#[tauri::command]
pub async fn pull_request_status(
    state: tauri::State<'_, AppState>,
) -> Result<Option<PullRequest>, String> {
    let root = workspace::primary_root_canon(state.inner())?;
    let Ok(remotes) = run("git", &root, &["remote", "-v"]).await else {
        return Ok(None);
    };
    if !remotes.contains("github.com") {
        return Ok(None);
    }
    let answer = match run_json(&root, &["pr", "view", "--json", PR_FIELDS]).await {
        Ok(answer) => answer,
        Err(error) if error.contains("no pull requests found") => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(mut pull_request) = parse_pull_request(&answer) else {
        return Ok(None);
    };
    // A branch name can be used again after its pull request was merged. The
    // old one only counts while the branch still is what was merged.
    if pull_request.state != "OPEN" {
        let head = run("git", &root, &["rev-parse", "HEAD"]).await?;
        return Ok((head == pull_request.head_commit).then_some(pull_request));
    }
    if let Some((owner, name, number)) = parse_url(&pull_request.url) {
        let threads = run_json(
            &root,
            &[
                "api",
                "graphql",
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("name={name}"),
                "-F",
                &format!("number={number}"),
                "-f",
                &format!("query={THREADS_QUERY}"),
            ],
        )
        .await;
        pull_request.unresolved_threads = threads.ok().as_ref().and_then(count_unresolved);
    }
    Ok(Some(pull_request))
}

/// `OPEN`, `MERGED` or `CLOSED` for a pull request seen earlier, whatever is
/// open now.
#[tauri::command]
pub async fn pull_request_state(url: String) -> Result<String, String> {
    if parse_url(&url).is_none() {
        return Err("Not a pull request on github.com".to_string());
    }
    let answer = run_json(
        &std::env::temp_dir(),
        &["pr", "view", &url, "--json", "state"],
    )
    .await?;
    Ok(text(&answer, "state"))
}

/// Merges a pull request the way its repository merges by default. GitHub
/// refuses if anything was pushed after `head_commit`, so what gets merged is
/// what the user was looking at.
#[tauri::command]
pub async fn pull_request_merge(
    state: tauri::State<'_, AppState>,
    url: String,
    head_commit: String,
) -> Result<(), String> {
    let root = workspace::primary_root_canon(state.inner())?;
    let (owner, name, _) = parse_url(&url).ok_or("Not a pull request on github.com")?;
    if head_commit.is_empty() || !head_commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Not a commit".to_string());
    }
    let repository = run_json(
        &root,
        &[
            "repo",
            "view",
            &format!("{owner}/{name}"),
            "--json",
            "viewerDefaultMergeMethod",
        ],
    )
    .await?;
    let method = match repository["viewerDefaultMergeMethod"].as_str() {
        Some("SQUASH") => "--squash",
        Some("REBASE") => "--rebase",
        _ => "--merge",
    };
    run(
        "gh",
        &root,
        &[
            "pr",
            "merge",
            &url,
            method,
            "--match-head-commit",
            &head_commit,
        ],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_an_open_pull_request() {
        let pull_request = parse_pull_request(&json!({
            "number": 12, "title": "Add totals", "url": "https://github.com/o/r/pull/12",
            "state": "OPEN", "isDraft": false, "baseRefName": "main", "headRefName": "feat/totals",
            "headRefOid": "abc123", "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
            "reviewDecision": "APPROVED", "statusCheckRollup": [],
        }))
        .unwrap();
        assert_eq!(pull_request.number, 12);
        assert_eq!(pull_request.base, "main");
        assert!(pull_request.can_merge && !pull_request.has_conflicts);
        assert_eq!(pull_request.checks, Checks::default());
    }

    #[test]
    fn a_blocked_or_conflicting_pull_request_cannot_be_merged() {
        for (mergeable, status) in [
            ("MERGEABLE", "BLOCKED"),
            ("CONFLICTING", "DIRTY"),
            ("UNKNOWN", "UNKNOWN"),
        ] {
            let pull_request = parse_pull_request(&json!({
                "number": 1, "mergeable": mergeable, "mergeStateStatus": status,
            }))
            .unwrap();
            assert!(!pull_request.can_merge);
            assert_eq!(pull_request.has_conflicts, mergeable == "CONFLICTING");
        }
    }

    #[test]
    fn counts_check_runs_and_commit_statuses() {
        let checks = count_checks(&json!([
            { "status": "COMPLETED", "conclusion": "SUCCESS" },
            { "status": "COMPLETED", "conclusion": "FAILURE" },
            { "status": "COMPLETED", "conclusion": "TIMED_OUT" },
            { "status": "COMPLETED", "conclusion": "SKIPPED" },
            { "status": "COMPLETED", "conclusion": "CANCELLED" },
            { "status": "IN_PROGRESS", "conclusion": "" },
            { "status": "QUEUED", "conclusion": "" },
            { "state": "SUCCESS" },
            { "state": "PENDING" },
            { "state": "ERROR" },
        ]));
        assert_eq!(
            checks,
            Checks {
                passed: 2,
                failed: 3,
                pending: 3,
                cancelled: 1
            }
        );
        assert_eq!(count_checks(&Value::Null), Checks::default());
    }

    #[test]
    fn takes_only_plain_pull_request_addresses() {
        assert_eq!(
            parse_url("https://github.com/owner/some.repo/pull/12"),
            Some(("owner", "some.repo", 12))
        );
        for url in [
            "https://github.com/owner/repo/issues/12",
            "https://github.com/owner/repo/pull/12/files",
            "https://github.com/owner/repo/pull/x",
            "https://github.com/-owner/repo/pull/12",
            "https://github.com/owner/re po/pull/12",
            "https://example.com/owner/repo/pull/12",
            "--help",
        ] {
            assert_eq!(parse_url(url), None, "{url}");
        }
    }

    #[test]
    fn counts_unresolved_threads_only_when_github_answered() {
        let answer = json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
            "nodes": [{ "isResolved": true }, { "isResolved": false }, { "isResolved": false }],
        } } } } });
        assert_eq!(count_unresolved(&answer), Some(2));
        assert_eq!(count_unresolved(&json!({ "data": null })), None);
    }
}
