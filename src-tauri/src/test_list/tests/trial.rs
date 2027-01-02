//! Runs real projects with real tools and compares what comes out with what the
//! names of their tests and the notes in their files say.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

static NUMBER: AtomicUsize = AtomicUsize::new(0);

fn out() -> Option<PathBuf> {
    std::env::var_os("LM_TRIAL_OUT").map(PathBuf::from)
}

pub(in crate::test_list) fn keep(folder: &Path) {
    let Some(out) = out() else { return };
    let to = out.join(format!("{:03}", NUMBER.load(Ordering::SeqCst)));
    let entries = walkdir::WalkDir::new(folder).into_iter();
    let entries = entries.filter_entry(|entry| {
        !entry
            .path()
            .extension()
            .is_some_and(|end| end == "xcresult")
    });
    for entry in entries
        .flatten()
        .filter(|entry| entry.file_type().is_file())
    {
        let to = to.join(entry.path().strip_prefix(folder).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(entry.path(), to).unwrap();
    }
}

fn expected(name: &str) -> Outcome {
    let name = name.to_lowercase();
    if name.contains("unreached") {
        Outcome::NotRun
    } else if name.contains("fail") {
        Outcome::Failed
    } else if name.contains("skip") {
        Outcome::Skipped
    } else {
        Outcome::Passed
    }
}

/// The line with this note, the first after `from` if there is one.
fn noted(root: &Path, path: &str, note: &str, from: u32) -> Option<u32> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let lines: Vec<u32> = text
        .lines()
        .zip(1..)
        .filter(|(line, _)| line.contains(note))
        .map(|(_, number)| number)
        .collect();
    let after = lines.iter().find(|line| **line >= from);
    after.or(lines.first()).copied()
}

async fn one(root: &Path, group: &str, chosen: Option<Vec<Chosen>>, what: &str) {
    let number = NUMBER.fetch_add(1, Ordering::SeqCst) + 1;
    let report = run(
        &AppState::default(),
        root,
        "trial",
        group,
        chosen,
        crate::test_support::RecordingProjector::shared(),
    )
    .await;
    println!("\n#{number:03} {group} | {what}");
    let report = match report {
        Ok(report) => report,
        Err(error) => return println!("  ERROR {error}"),
    };
    if let Some(out) = out() {
        let folder = out.join(format!("{number:03}"));
        std::fs::create_dir_all(&folder).unwrap();
        let text = serde_json::to_string_pretty(&report).unwrap();
        std::fs::write(folder.join("_report.json"), text).unwrap();
    }
    println!(
        "  {:?} in {} ms{}",
        report.ended,
        report.duration_ms,
        report.detail.as_deref().map_or_else(String::new, |detail| {
            let detail: String = detail.chars().take(600).collect();
            format!("\n    | {}", detail.replace('\n', "\n    | "))
        })
    );
    for file in &report.files {
        let broken = noted(root, &file.path, "BROKEN HERE", 0);
        let at = file.failure.as_ref().map(|failure| {
            let place = failure.place.as_ref();
            (
                place.map(|place| place.line),
                failure.message.lines().next(),
            )
        });
        let differs = at.map(|(line, _)| line) != broken.map(Some);
        println!(
            "  {} {}{}",
            if differs { "DIFFERS" } else { "ok     " },
            file.path,
            match (at, broken) {
                (None, None) => String::new(),
                other => format!(" {other:?}"),
            }
        );
        let known = report.group.files.iter().find(|one| one.path == file.path);
        let known = known.map_or(&[][..], |known| known.tests.as_slice());
        for (id, test) in &file.tests {
            let case = known.iter().find(|one| one.id == *id);
            let line = case.and_then(|case| case.line);
            let added = case.is_none_or(|case| case.added);
            let wanted = expected(id);
            let place = test.failure.as_ref().and_then(|one| one.place.as_ref());
            let place = place.map(|place| (place.path == file.path, place.line));
            let wanted_place = (wanted == Outcome::Failed)
                .then(|| noted(root, &file.path, "FAILS HERE", line.unwrap_or(0)))
                .flatten()
                .map(|line| (true, line));
            let fits = test.outcome == wanted && place == wanted_place;
            println!(
                "  {}   {} [{}{}] {:?} at {:?}{}{}",
                if fits { "ok     " } else { "DIFFERS" },
                id.replace('\n', " > "),
                line.map_or_else(|| "-".to_string(), |line| line.to_string()),
                if added { ", added" } else { "" },
                test.outcome,
                place.map(|(_, line)| line),
                if fits {
                    String::new()
                } else {
                    format!(
                        " WANTED {wanted:?} at {:?}",
                        wanted_place.map(|(_, line)| line)
                    )
                },
                test.failure.as_ref().map_or_else(String::new, |failure| {
                    let text: String = failure.message.chars().take(240).collect();
                    format!(
                        "\n             | {}",
                        text.replace('\n', "\n             | ")
                    )
                })
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a project"]
async fn real_projects() {
    let root = PathBuf::from(std::env::var_os("LM_TRIAL_PROJECT").expect("a project"));
    let root = crate::agent_worktrees::strip_verbatim(root.canonicalize().expect("it is there"));
    let singles = std::env::var_os("LM_TRIAL_SINGLES").is_some();
    let found = find::find(&root);
    for group in &found.groups {
        println!("GROUP {} {:?}", group.id, group.tool);
        for file in &group.files {
            println!("  {} {:?}", file.path, file.target);
            for test in &file.tests {
                println!("    {:?} {:?}", test.line, test.name);
            }
        }
    }
    for group in &found.groups {
        one(&root, &group.id, None, "everything").await;
        if !singles {
            continue;
        }
        for file in &group.files {
            let path = &file.path;
            one(&root, &group.id, Some(vec![choose(path, None)]), path).await;
            for (index, test) in file.tests.iter().enumerate() {
                let name: Vec<&str> = test.name.iter().map(String::as_str).collect();
                // Gradle can have kept what came out the first time.
                let times = if group.tool == Tool::Gradle && index == 0 { 2 } else { 1 };
                for _ in 0..times {
                    let chosen = vec![choose(path, Some(&[name.as_slice()]))];
                    let what = format!("{path} > {}", name.join(" > "));
                    one(&root, &group.id, Some(chosen), &what).await;
                }
            }
        }
    }
}
