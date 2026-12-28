//! The pull request of the branch that is checked out in the open workspace,
//! for the bar above the composer.
//!
//! Reads go through the user's own `gh`. Creating a pull request and merging it
//! are the writes: the user clicks them and confirms them, so like
//! [`crate::git::git_commit`] they are not routed through `permissions.rs`, and
//! no agent tool reaches them.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{workspace, AppState};

/// Longer than any answer GitHub gives, short enough that a dead connection
/// does not hold up the next look.
const GH_TIMEOUT: Duration = Duration::from_secs(30);

/// Commits and pushes run the hooks of the repository, which may test it first.
const HOOKS_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// GitHub refuses a longer description.
const MAX_BODY_CHARS: usize = 65_536;
/// Commits and branches offered in the window that creates one.
const MAX_LISTED: usize = 200;
const MAX_FILES: usize = 2_000;

const PR_FIELDS: &str = "number,title,url,state,isDraft,baseRefName,headRefName,headRefOid,\
mergeable,mergeStateStatus,reviewDecision,statusCheckRollup";

const DETAILS_QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){\
repository(owner:$owner,name:$name){pullRequest(number:$number){\
viewerCanEnableAutoMerge autoMergeRequest{enabledAt} \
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
    /// GitHub merges it by itself as soon as everything it asks for is there.
    pub merges_when_ready: bool,
    /// The repository allows that, and there is still something to wait for.
    pub can_merge_when_ready: bool,
}

/// What a new pull request of the open branch would be made of.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct NewPullRequest {
    pub branch: String,
    /// The branch it would be merged into.
    pub base: String,
    /// The oldest first.
    pub commits: Vec<Commit>,
    /// Changed files that are not in a commit yet.
    pub changed_files: Vec<String>,
    /// Branches of the repository on GitHub, as far as this checkout knows.
    pub bases: Vec<String>,
    /// The description the repository asks for.
    pub template: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Commit {
    pub subject: String,
    pub body: String,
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
        merges_when_ready: false,
        can_merge_when_ready: false,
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

fn add_details(pull_request: &mut PullRequest, answer: &Value) {
    let details = &answer["data"]["repository"]["pullRequest"];
    pull_request.unresolved_threads =
        details["reviewThreads"]["nodes"]
            .as_array()
            .map(|threads| {
                threads
                    .iter()
                    .filter(|thread| thread["isResolved"] == false)
                    .count()
            });
    pull_request.merges_when_ready = details["autoMergeRequest"].is_object();
    pull_request.can_merge_when_ready = details["viewerCanEnableAutoMerge"] == true;
}

async fn run(program: &str, root: &Path, args: &[&str]) -> Result<String, String> {
    run_for(GH_TIMEOUT, program, root, args).await
}

async fn run_for(
    timeout: Duration,
    program: &str,
    root: &Path,
    args: &[&str],
) -> Result<String, String> {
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
    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| format!("{program} did not answer in time"))?
        .map_err(|error| format!("Failed to run {program}: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    // Only the end: `git status` begins with a space that counts.
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string())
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
        let details = run_json(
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
                &format!("query={DETAILS_QUERY}"),
            ],
        )
        .await;
        if let Ok(details) = details {
            add_details(&mut pull_request, &details);
        }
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

/// The remote that a branch of this checkout is pushed to, out of `git remote -v`.
fn github_remote(remotes: &str) -> Option<&str> {
    let mut names = remotes
        .lines()
        .filter(|line| line.ends_with("(push)") && line.contains("github.com"))
        .filter_map(|line| line.split_whitespace().next());
    let first = names.next()?;
    Some(if first == "origin" || names.any(|name| name == "origin") {
        "origin"
    } else {
        first
    })
}

/// Commits as `git log` prints them with the format below.
const LOG_FORMAT: &str = "--format=%s%x1f%b%x1e";

fn parse_commits(log: &str) -> Vec<Commit> {
    log.split('\u{1e}')
        .filter_map(|entry| entry.trim_start_matches('\n').split_once('\u{1f}'))
        .map(|(subject, body)| Commit {
            subject: subject.to_string(),
            body: body.trim().to_string(),
        })
        .collect()
}

/// The names out of `git status --porcelain -z`, where a renamed file is
/// followed by its old name.
fn parse_changed_files(status: &str) -> Vec<String> {
    let mut files = Vec::new();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let Some((kind, name)) = entry.split_at_checked(3) else {
            continue;
        };
        files.push(name.to_string());
        if kind.starts_with(['R', 'C']) {
            entries.next();
        }
    }
    files
}

/// The description a repository asks for, from the places GitHub looks in.
fn template(repository: &Path) -> Option<String> {
    for folder in [".github", "", "docs"] {
        let Ok(entries) = std::fs::read_dir(repository.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "pull_request_template.md" | "pull_request_template.txt"
            ) && entry.metadata().is_ok_and(|file| {
                file.is_file() && file.len() <= MAX_BODY_CHARS as u64
            }) {
                return std::fs::read_to_string(entry.path()).ok();
            }
        }
    }
    None
}

/// Whether Git takes this as the name of a branch.
async fn is_branch_name(root: &Path, name: &str) -> bool {
    run("git", root, &["check-ref-format", "--branch", name])
        .await
        .is_ok_and(|checked| checked == name)
}

/// The branch that pull requests of this repository go into.
async fn default_base(root: &Path, remotes: &str, remote: &str) -> Result<String, String> {
    // With an `upstream` this checkout is of a fork, and only `gh` knows which
    // of the two repositories the user picked.
    if !remotes.lines().any(|line| line.starts_with("upstream\t")) {
        let head = format!("refs/remotes/{remote}/HEAD");
        if let Ok(name) = run("git", root, &["symbolic-ref", "--short", &head]).await {
            if let Some(name) = name.strip_prefix(&format!("{remote}/")) {
                return Ok(name.to_string());
            }
        }
    }
    let repository = run_json(root, &["repo", "view", "--json", "defaultBranchRef"]).await?;
    Ok(text(&repository["defaultBranchRef"], "name"))
}

/// What a pull request of the open branch would be made of, or `None` when
/// there is nothing to make one of. Does not change anything.
#[tauri::command]
pub async fn pull_request_draft(
    state: tauri::State<'_, AppState>,
) -> Result<Option<NewPullRequest>, String> {
    let root = workspace::primary_root_canon(state.inner())?;
    draft_in(&root).await
}

async fn draft_in(root: &Path) -> Result<Option<NewPullRequest>, String> {
    let Ok(remotes) = run("git", root, &["remote", "-v"]).await else {
        return Ok(None);
    };
    let Some(remote) = github_remote(&remotes) else {
        return Ok(None);
    };
    // Empty while a commit, a rebase or the like has no branch.
    let branch = run("git", root, &["branch", "--show-current"]).await?;
    if branch.is_empty() {
        return Ok(None);
    }
    let status = run(
        "git",
        root,
        &["status", "--porcelain", "-z", "--untracked-files=all"],
    )
    .await?;
    let mut changed_files = parse_changed_files(&status);
    changed_files.truncate(MAX_FILES);
    let base = default_base(root, &remotes, remote).await?;
    let range = format!("refs/remotes/{remote}/{base}..HEAD");
    let limit = format!("--max-count={MAX_LISTED}");
    // Without a copy of the base there is nothing to compare with.
    let log = run(
        "git",
        root,
        &["log", "--no-merges", "--reverse", &limit, LOG_FORMAT, &range],
    )
    .await
    .unwrap_or_default();
    let commits = parse_commits(&log);
    if commits.is_empty() && changed_files.is_empty() {
        return Ok(None);
    }
    let refs = run(
        "git",
        root,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            &format!("--count={MAX_LISTED}"),
            "--format=%(refname:lstrip=3)",
            &format!("refs/remotes/{remote}"),
        ],
    )
    .await
    .unwrap_or_default();
    let bases = refs
        .lines()
        .filter(|name| *name != "HEAD" && *name != branch)
        .map(str::to_string)
        .collect();
    let repository = run("git", root, &["rev-parse", "--show-toplevel"]).await?;
    Ok(Some(NewPullRequest {
        template: template(Path::new(&repository)),
        branch,
        base,
        commits,
        changed_files,
        bases,
    }))
}

/// What the user filled in.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestInput {
    title: String,
    body: String,
    base: String,
    is_draft: bool,
    /// Moves the work to a new branch of this name first.
    new_branch: Option<String>,
    /// Puts all changed files into a commit first.
    commit_changes: bool,
}

/// Creates the pull request: makes the branch and the commit if asked to,
/// pushes the branch, and opens the pull request on GitHub. Never pushes over
/// something that is there already. Returns its address.
#[tauri::command]
pub async fn pull_request_create(
    state: tauri::State<'_, AppState>,
    input: PullRequestInput,
) -> Result<String, String> {
    let root = workspace::primary_root_canon(state.inner())?;
    let (branch, base) = push_branch(&root, &input).await?;
    let mut args = vec!["pr", "create", "--title", input.title.trim(), "--body"];
    args.extend([input.body.as_str(), "--base", &base, "--head"]);
    let remotes = run("git", &root, &["remote", "-v"]).await?;
    let head = head_for_gh(&remotes, &branch);
    args.push(&head);
    if input.is_draft {
        args.push("--draft");
    }
    let answer = run_for(HOOKS_TIMEOUT, "gh", &root, &args).await?;
    answer
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| parse_url(line).is_some())
        .map(str::to_string)
        .ok_or_else(|| format!("Unexpected answer from gh: {answer}"))
}

/// A branch of a fork is named with the owner of the fork.
fn head_for_gh(remotes: &str, branch: &str) -> String {
    let is_fork = remotes.lines().any(|line| line.starts_with("upstream\t"));
    let owner = github_remote(remotes).and_then(|remote| {
        let line = remotes
            .lines()
            .find(|line| line.starts_with(&format!("{remote}\t")))?;
        let path = line.split("github.com").nth(1)?;
        path.trim_start_matches([':', '/']).split('/').next()
    });
    match owner {
        Some(owner) if is_fork => format!("{owner}:{branch}"),
        _ => branch.to_string(),
    }
}

/// Everything before GitHub is asked for the pull request. Returns the branch
/// and the base.
async fn push_branch(root: &Path, input: &PullRequestInput) -> Result<(String, String), String> {
    if input.title.trim().is_empty() {
        return Err("The pull request needs a title".to_string());
    }
    if input.body.chars().count() > MAX_BODY_CHARS {
        return Err("The description is too long for GitHub".to_string());
    }
    let base = input.base.trim().to_string();
    let new_branch = input.new_branch.as_deref().map(str::trim);
    for name in std::iter::once(base.as_str()).chain(new_branch) {
        if !is_branch_name(root, name).await {
            return Err(format!("'{name}' cannot be the name of a branch"));
        }
    }
    let remotes = run("git", root, &["remote", "-v"]).await?;
    let remote = github_remote(&remotes).ok_or("This folder has no repository on GitHub")?;
    if let Some(name) = new_branch {
        run("git", root, &["switch", "--create", name]).await?;
    }
    let branch = run("git", root, &["branch", "--show-current"]).await?;
    if branch.is_empty() {
        return Err("No branch is checked out".to_string());
    }
    if branch == base {
        return Err(format!("The work is on '{base}' itself and needs its own branch"));
    }
    if input.commit_changes {
        run("git", root, &["add", "--all"]).await?;
        let title = input.title.trim();
        run_for(HOOKS_TIMEOUT, "git", root, &["commit", "--message", title]).await?;
    }
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    let push = ["push", "--set-upstream", remote, &refspec];
    run_for(HOOKS_TIMEOUT, "git", root, &push).await?;
    Ok((branch, base))
}

/// How a repository merges by default, as an argument of `gh pr merge`.
async fn merge_method(root: &Path, owner: &str, name: &str) -> Result<&'static str, String> {
    let repository = run_json(
        root,
        &[
            "repo",
            "view",
            &format!("{owner}/{name}"),
            "--json",
            "viewerDefaultMergeMethod",
        ],
    )
    .await?;
    Ok(match repository["viewerDefaultMergeMethod"].as_str() {
        Some("SQUASH") => "--squash",
        Some("REBASE") => "--rebase",
        _ => "--merge",
    })
}

/// Lets GitHub merge a pull request by itself once its checks and reviews are
/// there, or takes that back. It then happens without this app, and with what
/// was pushed until then.
#[tauri::command]
pub async fn pull_request_merge_when_ready(
    state: tauri::State<'_, AppState>,
    url: String,
    on: bool,
) -> Result<(), String> {
    let root = workspace::primary_root_canon(state.inner())?;
    let (owner, name, _) = parse_url(&url).ok_or("Not a pull request on github.com")?;
    if on {
        let method = merge_method(&root, owner, name).await?;
        run("gh", &root, &["pr", "merge", &url, "--auto", method]).await?;
    } else {
        run("gh", &root, &["pr", "merge", &url, "--disable-auto"]).await?;
    }
    Ok(())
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
    let method = merge_method(&root, owner, name).await?;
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
    fn adds_what_only_the_graphql_api_knows() {
        let mut pull_request = parse_pull_request(&json!({ "number": 1 })).unwrap();
        add_details(&mut pull_request, &json!({ "data": null }));
        assert_eq!(pull_request.unresolved_threads, None);
        assert!(!pull_request.merges_when_ready && !pull_request.can_merge_when_ready);
        let answer = json!({ "data": { "repository": { "pullRequest": {
            "viewerCanEnableAutoMerge": true, "autoMergeRequest": { "enabledAt": "2026-12-25T10:00:00Z" },
            "reviewThreads": { "nodes": [{ "isResolved": true }, { "isResolved": false }, { "isResolved": false }] },
        } } } });
        add_details(&mut pull_request, &answer);
        assert_eq!(pull_request.unresolved_threads, Some(2));
        assert!(pull_request.merges_when_ready && pull_request.can_merge_when_ready);
    }

    #[test]
    fn picks_the_remote_and_names_the_branch_of_a_fork() {
        let own = "origin\thttps://github.com/me/app.git (fetch)\norigin\thttps://github.com/me/app.git (push)";
        let fork = format!(
            "{own}\nupstream\tgit@github.com:them/app.git (fetch)\nupstream\tgit@github.com:them/app.git (push)"
        );
        let other = "backup\t/mnt/app.git (push)\nhub\tgit@github.com:me/app.git (push)";
        assert_eq!(github_remote(own), Some("origin"));
        assert_eq!(github_remote(&fork), Some("origin"));
        assert_eq!(github_remote(other), Some("hub"));
        assert_eq!(github_remote("origin\t/mnt/app.git (push)"), None);
        assert_eq!(head_for_gh(own, "feat/x"), "feat/x");
        assert_eq!(head_for_gh(&fork, "feat/x"), "me:feat/x");
    }

    #[test]
    fn reads_changed_files_with_odd_names_and_renames() {
        let status = " M a b.txt\0R  new.rs\0old.rs\0?? ünï.md\0";
        assert_eq!(
            parse_changed_files(status),
            ["a b.txt", "new.rs", "ünï.md"]
        );
        assert!(parse_changed_files("").is_empty());
    }

    /// A checkout of a repository with one commit on `main`, whose remote is
    /// a folder that looks like GitHub.
    struct Checkout(std::path::PathBuf);

    impl Checkout {
        async fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("little-monkey-pr-{}", uuid::Uuid::new_v4()));
            let remote = folder.join("github.com/me/app.git");
            std::fs::create_dir_all(&remote).unwrap();
            std::fs::create_dir_all(folder.join("app")).unwrap();
            let checkout = Self(folder);
            run("git", &remote, &["init", "--bare", "-b", "main"])
                .await
                .unwrap();
            checkout.git(&["init", "-b", "main"]).await;
            for (key, value) in [
                ("user.name", "Test"),
                ("user.email", "test@example.com"),
                ("commit.gpgsign", "false"),
            ] {
                checkout.git(&["config", key, value]).await;
            }
            checkout.write("a.txt", "one");
            checkout.git(&["add", "-A"]).await;
            checkout.git(&["commit", "-m", "First"]).await;
            let address = remote.to_string_lossy().into_owned();
            checkout.git(&["remote", "add", "origin", &address]).await;
            checkout.git(&["push", "-u", "origin", "main"]).await;
            checkout
                .git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"])
                .await;
            checkout
        }

        fn root(&self) -> std::path::PathBuf {
            self.0.join("app")
        }

        async fn git(&self, args: &[&str]) -> String {
            run("git", &self.root(), args).await.unwrap()
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.root().join(name), text).unwrap();
        }
    }

    impl Drop for Checkout {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn input(new_branch: Option<&str>, commit_changes: bool) -> PullRequestInput {
        PullRequestInput {
            title: " Add totals ".to_string(),
            body: String::new(),
            base: "main".to_string(),
            is_draft: false,
            new_branch: new_branch.map(str::to_string),
            commit_changes,
        }
    }

    #[tokio::test]
    async fn says_what_a_pull_request_would_be_made_of() {
        let checkout = Checkout::new().await;
        assert_eq!(draft_in(&checkout.root()).await.unwrap(), None);

        checkout.git(&["switch", "-c", "feat/totals"]).await;
        checkout.write("b.txt", "two");
        checkout.git(&["add", "-A"]).await;
        checkout
            .git(&["commit", "-m", "Add totals", "-m", "They were missing."])
            .await;
        checkout.write("a.txt", "changed");
        std::fs::create_dir(checkout.root().join(".github")).unwrap();
        checkout.write(".github/PULL_REQUEST_TEMPLATE.md", "## Why");
        let draft = draft_in(&checkout.root()).await.unwrap().unwrap();
        assert_eq!(
            draft,
            NewPullRequest {
                branch: "feat/totals".to_string(),
                base: "main".to_string(),
                commits: vec![Commit {
                    subject: "Add totals".to_string(),
                    body: "They were missing.".to_string()
                }],
                changed_files: vec![
                    "a.txt".to_string(),
                    ".github/PULL_REQUEST_TEMPLATE.md".to_string()
                ],
                bases: vec!["main".to_string()],
                template: Some("## Why".to_string()),
            }
        );

        checkout.git(&["switch", "--detach"]).await;
        assert_eq!(draft_in(&checkout.root()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn moves_the_work_to_its_own_branch_and_pushes_it() {
        let checkout = Checkout::new().await;
        checkout.write("b.txt", "two");
        let root = checkout.root();
        let refused = push_branch(&root, &input(None, true)).await.unwrap_err();
        assert!(refused.contains("needs its own branch"), "{refused}");
        for bad in ["", "-x", "a b", "a..b", "@{-1}"] {
            assert!(push_branch(&root, &input(Some(bad), true)).await.is_err());
        }
        // Nothing of that has changed anything.
        assert_eq!(checkout.git(&["branch", "--show-current"]).await, "main");
        assert_eq!(checkout.git(&["status", "--porcelain"]).await, "?? b.txt");

        let pushed = push_branch(&root, &input(Some("add-totals"), true)).await;
        assert_eq!(pushed.unwrap(), ("add-totals".to_string(), "main".to_string()));
        assert_eq!(checkout.git(&["log", "-1", "--format=%s"]).await, "Add totals");
        assert_eq!(checkout.git(&["status", "--porcelain"]).await, "");
        assert_eq!(
            checkout.git(&["rev-parse", "origin/add-totals"]).await,
            checkout.git(&["rev-parse", "HEAD"]).await
        );
        assert_ne!(
            checkout.git(&["rev-parse", "main"]).await,
            checkout.git(&["rev-parse", "HEAD"]).await
        );
    }

    #[tokio::test]
    async fn never_pushes_over_what_is_there() {
        let checkout = Checkout::new().await;
        checkout.git(&["switch", "-c", "feat"]).await;
        checkout.write("b.txt", "theirs");
        push_branch(&checkout.root(), &input(None, true)).await.unwrap();
        checkout.git(&["commit", "--amend", "-m", "Another"]).await;
        assert!(push_branch(&checkout.root(), &input(None, false)).await.is_err());
        assert_eq!(
            checkout.git(&["log", "-1", "--format=%s", "origin/feat"]).await,
            "Add totals"
        );
    }
}
