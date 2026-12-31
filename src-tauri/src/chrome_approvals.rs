//! Answers to the agent's questions from the panel beside a page.
//!
//! What the panel says reaches the app in a file, which every program of the
//! user could write as well, also one that the agent has started. So a plain
//! "yes" from there counts for nothing. The extension signs its answer with a key
//! that its browser never hands out, and the app takes it only from a browser
//! that the user has paired:
//!
//! 1. The app shows a code, in its own window and nowhere else.
//! 2. The user types it into the panel. The extension sends its public key with a
//!    proof that it knows the code. The code itself is never written down, and it
//!    is too long to be found out from the proof before it expires.
//! 3. The app keeps the public key in the system's keychain.
//!
//! An answer names the question and carries the text that the user has read, so
//! it is good for that one step only, and not when the panel was made to show
//! something else. Only steps in the browser are answered there. A command, a
//! file, or anything the app calls sensitive stays with the app.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::rand::SecureRandom;
use ring::{hmac, signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Manager;

use crate::run_ledger::StoredApproval;
use crate::run_protocol::{PermissionDecision, RiskLevel, RunEvent};
use crate::AppState;

static KEYCHAIN_SERVICE: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::profiles::keychain_service("com.littlemonkey.app"));
const KEYCHAIN_ACCOUNT: &str = "chrome-panel:paired-browsers";

/// Without letters and digits that look alike. 32 of them, so a byte picks one
/// evenly.
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 8;
const CODE_TIME: Duration = Duration::from_secs(3 * 60);
const MOST_TRIES: u8 = 5;
const MOST_BROWSERS: usize = 10;
const MOST_NAME_CHARS: usize = 60;
/// The only tool whose steps are answered beside the page.
const TOOL: &str = "chrome_browser";

struct Code {
    code: String,
    until: Instant,
    tries: u8,
}

static CODE: Mutex<Option<Code>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PairedBrowser {
    /// As the browser calls itself. Only for the user to tell them apart.
    name: String,
    key: String,
    since_ms: u64,
}

/// What the settings show. The key is of no use to them.
#[derive(Debug, Serialize)]
pub struct PairedBrowserView {
    name: String,
    since_ms: u64,
}

/// The extension wants to be paired.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Pairing {
    name: String,
    /// A P-256 point in base64, as WebCrypto exports it.
    key: String,
    /// HMAC-SHA256 with the code over both of them.
    proof: String,
}

/// An answer that the user gave in the panel.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SignedAnswer {
    run: String,
    request: String,
    decision: PanelDecision,
    signature: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PanelDecision {
    AllowOnce,
    AllowForRun,
    Deny,
}

impl PanelDecision {
    fn name(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow_once",
            Self::AllowForRun => "allow_for_run",
            Self::Deny => "deny",
        }
    }
}

// ----------------------------------------------------------------- pairing

fn new_code() -> Result<String, String> {
    let mut bytes = [0; CODE_LENGTH];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "This computer gave no random numbers".to_string())?;
    let letter = |byte: &u8| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]);
    Ok(bytes.iter().map(letter).collect())
}

fn pairing_text(name: &str, key: &str) -> String {
    format!("little-monkey pair 1\n{key}\n{name}")
}

/// Whether `pairing` comes from somebody who has read the code. It ends with the
/// first right answer, and after a few wrong ones.
fn check_code(slot: &mut Option<Code>, pairing: &Pairing) -> Result<(), String> {
    const NO_CODE: &str = "The code has expired. Show a new one in Little Monkey.";
    let Some(code) = slot.as_mut().filter(|code| Instant::now() < code.until) else {
        *slot = None;
        return Err(NO_CODE.to_string());
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, code.code.as_bytes());
    let text = pairing_text(&pairing.name, &pairing.key);
    let proof = STANDARD.decode(&pairing.proof).unwrap_or_default();
    if hmac::verify(&key, text.as_bytes(), &proof).is_ok() {
        *slot = None;
        return Ok(());
    }
    code.tries += 1;
    if code.tries >= MOST_TRIES {
        *slot = None;
        return Err(NO_CODE.to_string());
    }
    Err("This is not the code that Little Monkey shows.".to_string())
}

fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(&KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|error| error.to_string())
}

fn paired() -> Result<Vec<PairedBrowser>, String> {
    match entry()?.get_password() {
        Ok(browsers) => serde_json::from_str(&browsers).map_err(|error| error.to_string()),
        Err(keyring::Error::NoEntry) => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn keep(browsers: &[PairedBrowser]) -> Result<(), String> {
    let browsers = serde_json::to_string(browsers).map_err(|error| error.to_string())?;
    entry()?
        .set_password(&browsers)
        .map_err(|error| error.to_string())
}

/// `browsers` with one more, the oldest leaving when there are too many.
fn with_browser(mut browsers: Vec<PairedBrowser>, new: PairedBrowser) -> Vec<PairedBrowser> {
    browsers.retain(|browser| browser.key != new.key);
    browsers.push(new);
    let extra = browsers.len().saturating_sub(MOST_BROWSERS);
    browsers.drain(..extra);
    browsers
}

pub(crate) fn pair(pairing: &Pairing) -> Result<(), String> {
    let point = STANDARD.decode(&pairing.key).unwrap_or_default();
    let is_point = point.len() == 65 && point[0] == 4;
    if !is_point || pairing.name.chars().count() > MOST_NAME_CHARS {
        return Err("This is not a key of the extension".to_string());
    }
    check_code(
        &mut CODE.lock().unwrap_or_else(PoisonError::into_inner),
        pairing,
    )?;
    let since_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
    let browser = PairedBrowser {
        name: pairing.name.clone(),
        key: pairing.key.clone(),
        since_ms,
    };
    keep(&with_browser(paired()?, browser))
}

/// No browser can answer any more.
pub(crate) fn forget_all() -> Result<(), String> {
    *CODE.lock().unwrap_or_else(PoisonError::into_inner) = None;
    match entry()?.delete_credential() {
        Err(error) if !matches!(error, keyring::Error::NoEntry) => Err(error.to_string()),
        _ => Ok(()),
    }
}

/// Shows a code for a browser to be paired with, for a few minutes.
#[tauri::command]
pub async fn chrome_pairing_code() -> Result<String, String> {
    let code = new_code()?;
    *CODE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Code {
        code: code.clone(),
        until: Instant::now() + CODE_TIME,
        tries: 0,
    });
    Ok(code)
}

#[tauri::command]
pub async fn chrome_paired_browsers() -> Result<Vec<PairedBrowserView>, String> {
    let view = |PairedBrowser { name, since_ms, .. }| PairedBrowserView { name, since_ms };
    Ok(paired()?.into_iter().map(view).collect())
}

#[tauri::command]
pub async fn chrome_unpair_browsers() -> Result<(), String> {
    forget_all()
}

// --------------------------------------------------------------- answering

/// What the extension signs. The text of the question is in it as its hash, so
/// that no line of it can pass for another part.
fn answer_text(answer: &SignedAnswer, operation: &str, question: &str) -> String {
    let question = Sha256::digest(question.as_bytes());
    format!(
        "little-monkey answer 1\n{}\n{}\n{operation}\n{}\n{question:x}",
        answer.run,
        answer.request,
        answer.decision.name()
    )
}

/// Whether one of `browsers` gave this answer to this question.
fn is_signed(
    browsers: &[PairedBrowser],
    answer: &SignedAnswer,
    operation: &str,
    question: &str,
) -> bool {
    let text = answer_text(answer, operation, question);
    has_signature(browsers, &text, &answer.signature)
}

fn has_signature(browsers: &[PairedBrowser], text: &str, signature: &str) -> bool {
    let signature = STANDARD.decode(signature).unwrap_or_default();
    browsers.iter().any(|browser| {
        STANDARD.decode(&browser.key).is_ok_and(|key| {
            signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key)
                .verify(text.as_bytes(), &signature)
                .is_ok()
        })
    })
}

/// Whether a paired browser recorded this workflow. Only then does a schedule
/// that comes along with it run by itself.
pub(crate) fn is_own_workflow(workflow: &str, signature: &str) -> Result<bool, String> {
    let text = format!("little-monkey workflow 1\n{workflow}");
    Ok(has_signature(&paired()?, &text, signature))
}

/// The question as it was asked, if it may be answered beside the page.
fn question_for_panel(approval: &StoredApproval, event: &RunEvent) -> Result<String, String> {
    match event {
        RunEvent::PermissionRequested {
            request_id,
            detail,
            risk_level,
            ..
        } if *request_id == approval.request_id
            && approval.tool_name == TOOL
            && *risk_level != Some(RiskLevel::High) =>
        {
            Ok(detail.clone())
        }
        _ => Err("This question can only be answered in Little Monkey".to_string()),
    }
}

/// Passes an answer from the panel on to the turn that waits for it.
pub(crate) fn answer(app: &tauri::AppHandle, answer: &SignedAnswer) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (approval, event) = crate::run_commands::with_ledger(app, state.inner(), |ledger| {
        let Some(approval) = ledger.load_approval(&answer.run, &answer.request)? else {
            return Ok(None);
        };
        let before = approval.requested_sequence.saturating_sub(1);
        let event = ledger.load_events(&answer.run, before, 1)?.pop();
        Ok(event.map(|event| (approval, event.event)))
    })?
    .ok_or("There is no such question any more")?;
    let question = question_for_panel(&approval, &event)?;
    if !is_signed(&paired()?, answer, &approval.operation_sha256, &question) {
        return Err("This browser is not paired with Little Monkey".to_string());
    }
    let main = app
        .get_webview_window("main")
        .ok_or("The Little Monkey window is closed")?;
    crate::run_commands::run_decide_permission(
        app.clone(),
        main.as_ref().window(),
        state,
        answer.run.clone(),
        answer.request.clone(),
        approval.operation_sha256,
        match answer.decision {
            PanelDecision::AllowOnce => PermissionDecision::AllowOnce,
            PanelDecision::AllowForRun => PermissionDecision::AllowForRun,
            PanelDecision::Deny => PermissionDecision::Deny,
        },
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair;

    fn code(text: &str) -> Option<Code> {
        Some(Code {
            code: text.to_string(),
            until: Instant::now() + CODE_TIME,
            tries: 0,
        })
    }

    fn pairing(code: &str, name: &str) -> Pairing {
        let key = STANDARD.encode([4; 65]);
        let mac = hmac::Key::new(hmac::HMAC_SHA256, code.as_bytes());
        let proof = hmac::sign(&mac, pairing_text(name, &key).as_bytes());
        Pairing {
            name: name.to_string(),
            key,
            proof: STANDARD.encode(proof),
        }
    }

    #[test]
    fn a_code_works_once_and_not_for_a_guess() {
        assert_eq!(new_code().unwrap().len(), CODE_LENGTH);
        assert_ne!(new_code().unwrap(), new_code().unwrap());

        let mut slot = code("ABCDEFGH");
        assert!(check_code(&mut slot, &pairing("ABCDEFGH", "Chrome")).is_ok());
        assert!(check_code(&mut slot, &pairing("ABCDEFGH", "Chrome")).is_err());

        // Somebody who saw the message cannot put another key or name into it.
        let mut slot = code("ABCDEFGH");
        let mut changed = pairing("ABCDEFGH", "Chrome");
        changed.key = STANDARD.encode([5; 65]);
        assert!(check_code(&mut slot, &changed).is_err());

        for _ in 1..MOST_TRIES {
            assert!(check_code(&mut slot, &pairing("AAAAAAAA", "Chrome")).is_err());
        }
        assert!(check_code(&mut slot, &pairing("ABCDEFGH", "Chrome")).is_err());

        let mut slot = code("ABCDEFGH");
        slot.as_mut().unwrap().until = Instant::now();
        assert!(check_code(&mut slot, &pairing("ABCDEFGH", "Chrome")).is_err());
        assert!(pair(&Pairing {
            key: "bm90IGEga2V5".to_string(),
            ..pairing("ABCDEFGH", "Chrome")
        })
        .is_err());
    }

    #[test]
    fn an_answer_counts_only_for_what_was_asked_and_read() {
        let random = ring::rand::SystemRandom::new();
        let algorithm = &signature::ECDSA_P256_SHA256_FIXED_SIGNING;
        let document = signature::EcdsaKeyPair::generate_pkcs8(algorithm, &random).unwrap();
        let pair =
            signature::EcdsaKeyPair::from_pkcs8(algorithm, document.as_ref(), &random).unwrap();
        let browsers = [PairedBrowser {
            name: "Chrome".to_string(),
            key: STANDARD.encode(pair.public_key()),
            since_ms: 1,
        }];
        let question = "Click \"Pay\" (button) on shop.example in your Chrome";
        let mut answer = SignedAnswer {
            run: "run-1".to_string(),
            request: "request-1".to_string(),
            decision: PanelDecision::AllowOnce,
            signature: String::new(),
        };
        let text = answer_text(&answer, "aa", question);
        answer.signature = STANDARD.encode(pair.sign(&random, text.as_bytes()).unwrap());

        assert!(is_signed(&browsers, &answer, "aa", question));
        assert!(!is_signed(&[], &answer, "aa", question));
        assert!(!is_signed(&browsers, &answer, "bb", question));
        // The panel showed something else.
        assert!(!is_signed(&browsers, &answer, "aa", "Read shop.example"));
        answer.decision = PanelDecision::AllowForRun;
        assert!(!is_signed(&browsers, &answer, "aa", question));
    }

    /// Made by approval.js in a browser, so that both sides mean the same.
    #[test]
    fn what_the_extension_sends_is_understood() {
        const KEY: &str = "BIfkifvHSYQbnvusV3KUsyJMjKw2hnZto2YCh9+E2tKyPO1LBhyFYHdpK8cvMz+Et/UWcKg6uNGgIDjyPg2JMFo=";
        let from_browser = Pairing {
            name: "Google Chrome".to_string(),
            key: KEY.to_string(),
            proof: "qPFMH3JrfHr2dCBC6WRMnhx0ITB/p9yu2DopterIfnE=".to_string(),
        };
        assert!(check_code(&mut code("ABCDEFGH"), &from_browser).is_ok());

        let browsers = [PairedBrowser {
            name: "Google Chrome".to_string(),
            key: KEY.to_string(),
            since_ms: 1,
        }];
        let answer = SignedAnswer {
            run: "run-1".to_string(),
            request: "request-1".to_string(),
            decision: PanelDecision::AllowOnce,
            signature: "5v1x+OndyIfznsp0FTW2WPn2uUS3IfSqOetFDuG0hvptMjSeF03TnW/wWZw/3uqHq8RDD6PwZFbgjrSp75ZgtA==".to_string(),
        };
        let question = "Click \"Köp nu\" (button) on shop.example in your Chrome";
        assert!(is_signed(&browsers, &answer, "aa", question));
    }

    #[test]
    fn only_harmless_steps_in_the_browser_are_answered_there() {
        let approval = |tool: &str| StoredApproval {
            run_id: "run-1".to_string(),
            request_id: "request-1".to_string(),
            tool_call_id: "call-1".to_string(),
            tool_name: tool.to_string(),
            operation_sha256: "aa".to_string(),
            requested_sequence: 3,
            awaiting_sequence: None,
            expires_at_ms: 1,
            decision: None,
            decided_sequence: None,
            decided_by: None,
        };
        let asked = |request: &str, risk_level: Option<RiskLevel>| RunEvent::PermissionRequested {
            request_id: request.to_string(),
            tool_call_id: "call-1".to_string(),
            tool_name: TOOL.to_string(),
            operation_sha256: "aa".to_string(),
            expires_at_ms: 1,
            detail: "Click".to_string(),
            risk_level,
            risk_reason: None,
        };
        let step = approval(TOOL);
        assert_eq!(question_for_panel(&step, &asked("request-1", None)).unwrap(), "Click");
        assert!(question_for_panel(&step, &asked("request-1", Some(RiskLevel::High))).is_err());
        assert!(question_for_panel(&step, &asked("request-2", None)).is_err());
        assert!(question_for_panel(&approval("run_shell"), &asked("request-1", None)).is_err());
    }

    #[test]
    fn a_browser_is_kept_once_and_the_oldest_leaves() {
        let browser = |key: usize| PairedBrowser {
            name: "Chrome".to_string(),
            key: key.to_string(),
            since_ms: 0,
        };
        let mut browsers = Vec::new();
        for key in 0..=MOST_BROWSERS {
            browsers = with_browser(browsers, browser(key));
        }
        browsers = with_browser(browsers, browser(3));
        assert_eq!(browsers.len(), MOST_BROWSERS);
        assert_eq!(browsers.first(), Some(&browser(1)));
        assert_eq!(browsers.last(), Some(&browser(3)));
    }
}
