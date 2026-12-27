/**
 * Why something failed, recognised from the English text of an error.
 *
 * The native core, the command line, the engines and the services all report
 * in English, in thousands of different sentences. Most of them come down to a
 * few dozen causes: no connection, no permission, a full disk. Those are said
 * in the chosen language, and the original text stays behind them, because it
 * is what a search or a bug report needs.
 *
 * The first cause that fits is taken, so the exact ones stand before the
 * general ones. A text that fits none is shown as it is.
 */
const CAUSES: readonly (readonly [cause: string, text: RegExp])[] = [
  ["cancelled", /\bcancell?ed\b|\baborterror\b|operation was aborted|aborted by the user/i],
  ["killSwitch", /kill switch/i],
  ["noWorkspace", /no workspace (folder )?is open|(open|attach) (a|at least one) (primary )?(local )?workspace/i],
  ["outsideWorkspace", /escapes? (the|an attached) workspace|outside (of )?the (workspace|project)/i],
  ["noModelChosen", /no (ollama |ai provider |chat )?model (is )?selected|select and connect a chat model|enter a local ollama model/i],
  ["ollamaNotRunning", /ollama (isn't|is not) running|(reach|reaching) ollama|ollama to become reachable/i],
  ["contextTooLong", /context (length|window|budget|size) (exceeded|is too)|exceeds? .{0,40}context|maximum context|prompt is too long|context_length_exceeded/i],
  ["noCredit", /insufficient_quota|exceeded your current quota|credit balance|payment required|\b(http|status)\D{0,12}402\b/i],
  ["tooManyRequests", /too many requests|rate.?limit|\b(http|status|error)\D{0,12}429\b/i],
  ["hostKey", /host key verification failed|remote host identification has changed/i],
  ["loginRefused", /permission denied \((publickey|password|keyboard)/i],
  ["modelLocked", /gated (repo|model)|accept the (licen[cs]e|terms|conditions)/i],
  ["keyRefused", /unauthori[sz]ed|(invalid|incorrect|expired|bad) .{0,20}(api.?key|token|credentials)|rejected the (token|key|password|credentials?|login)|invalid_api_key|authentication_error|\b(http|status|error)\D{0,12}401\b/i],
  ["keyMissing", /api key is required|no .{0,30}(api key|token|credentials) (is )?(saved|stored|configured|set)|missing (secret|api key|token)|token set not found/i],
  ["notAllowed", /\bforbidden\b|\b(http|status|error)\D{0,12}403\b/i],
  ["keychain", /keychain|keyring|secret service/i],
  ["diskFull", /no space left|disk (is )?full|not enough (disk )?space|\benospc\b|os error (28|112)\b/i],
  ["outOfMemory", /out of memory|cannot allocate memory|(insufficient|not enough) memory|failed to allocate|os error 12\b/i],
  ["readOnly", /read-only file ?system|\berofs\b|os error 30\b/i],
  ["addressInUse", /address (is )?already in use|\beaddrinuse\b|port \S+ is (already )?in use|os error (98|48|10048)\b/i],
  ["microphone", /notallowederror|microphone .{0,40}(denied|not allowed|refused)|(denied|refused) .{0,40}microphone/i],
  ["noPermission", /permission denied|access is denied|operation not permitted|\b(eacces|eperm)\b|os error (1|5|13)\b/i],
  ["nothingAnswers", /connection refused|actively refused|\beconnrefused\b|os error (61|111|10061)\b/i],
  ["unknownServer", /dns error|dns (resolution|returned)|lookup address|name or service not known|no such host|\benotfound\b|getaddrinfo/i],
  ["certificate", /certificate|tls handshake|unknownissuer/i],
  ["timedOut", /timed? ?out|deadline (has )?(elapsed|exceeded)|\betimedout\b|did not .{0,40}(in time|within \d)/i],
  ["serverTrouble", /internal server error|bad gateway|service unavailable|overloaded|\b(http|status|error)\D{0,12}5\d\d\b/i],
  ["noConnection", /error sending request|failed to fetch|networkerror|network (is )?(unreachable|error|down)|connection (was )?(reset|aborted|closed|lost)|(failed|unable|could not|cannot) (to )?(reach|connect)|unreachable|\b(econnreset|enetunreach|ehostunreach)\b/i],
  ["modelMissing", /model .{0,80}(not found|does not exist|not (currently )?installed|no longer (available|installed)|not been downloaded)/i],
  ["pageMissing", /\b(http|status|error)\D{0,12}404\b|404 not found/i],
  ["databaseBusy", /database is locked|sqlite_busy/i],
  ["restartApp", /\bpoisoned\b/i],
  ["appData", /app(lication)?[ -]?data/i],
  ["clock", /system (clock|time) (is|exceeds)|clock is (beyond|before)/i],
  ["programMissing", /command not found|program not found|(is|was) not installed|executable (file )?not found|not recognized as an internal/i],
  ["fileMissing", /no such file or directory|cannot find the (file|path)|(file|path|folder|directory) not found|\benoent\b|os error [23]\b/i],
  ["noRepository", /not a git repository/i],
  ["onlyHere", /(is|are) only (available|supported)|(available|supported) only (on|for)|not (available|supported) on this|requires (macos|windows|linux|apple silicon)|is a macos feature|requires the desktop app/i],
  ["signature", /signature .{0,30}(invalid|failed|mismatch|not match)|(checksum|digest|hash) (mismatch|does not match)/i],
  ["expired", /\bexpired\b/i],
  ["tooLarge", /too large|\bexceed(s|ed)?\b|(is )?larger than|too (many (?!requests)|long|deep|big)|(at most|more than|no more than|up to) \d|limit (is |was |has been )?reached|\bbudget\b|budget_exceeded|\bceiling\b/i],
  ["tooSmall", /too (short|small|few)|at least \d|fewer than \d/i],
  ["alreadyRunning", /already (running|in progress|being|active|pending|started|open)|wait (for|until) /i],
  ["alreadyThere", /already (exists|installed|there|present)|file exists|\beexist\b/i],
  ["twice", /\bduplicated?\b|\btwice\b|more than once|\bcollid(es?|ing)\b|\bcollision\b|must be unique|already (registered|used|taken|claimed|bound|connected|listed|has|have|contains)\b/i],
  ["gone", /no longer (exists|present|available|installed|valid|loaded|attached)|disappeared/i],
  ["entryMissing", /(cannot|can't|must not|may not) be (empty|blank)|must be non-empty|\bis (required|empty|missing)\b|requires a non-empty|^(enter|add|describe|paste) /i],
  ["choiceMissing", /^(select|choose|pick|open|generate|review|approve|create|prepare) .+ (first|before )|^(select|choose|pick) (a|an|at least one|the) /i],
  ["secretInside", /(contains?|holds?|with|has) (a |an )?(name or a )?(private key|secret|credential|password)/i],
  ["badAddress", /invalid .{0,40}url|url has no (host|port)|relative url without a base|must (start with|use) https?:/i],
  ["emptyAnswer", /returned (no|an empty|(an? )?(\w+ )?(invalid|unusable|incomplete|unexpected|malformed|truncated|unsupported|wrong))\b|(empty|invalid|unexpected|malformed) (response|reply|answer)|(response|reply|answer|stream) .{0,20}(contains? no|has no|had no|ended|was empty|is empty)|did not (return|answer|reply|respond)/i],
  ["badData", /expected value at line|unexpected (token|end of)|not (a )?valid (json|yaml|csv)|must be valid json|invalid json|corrupt|malformed|truncated|incomplete|unreadable|(is |are |was )?not (valid )?(json|yaml|utf-?8|base64|an? (json )?(object|array|number|list))\b|^(decode|parse|deserialize) |(failed|could not|cannot) (to )?(parse|decode|deserialize)/i],
  ["programStopped", /exited|exit (code|status)|terminated by signal|broken pipe/i],
  ["notStarted", /(failed|could not|cannot|unable) (to )?(start|spawn|run|launch|initialize)/i],
  ["notSaved", /(failed|could not|cannot|unable) (to )?(save|write|create|store|publish|persist|finalize|serialize|encode|stage|protect)/i],
  ["notRemoved", /(failed|could not|cannot|unable) (to )?(remove|delete|clear|unload)/i],
  ["notRead", /(failed|could not|cannot|unable) (to )?(read|open|load|inspect|stat|list|resolve|canonicalize|access)/i],
  ["notFound", /\bnot found\b|(was|were|could not be) found|^unknown |^no such |^no \S+ (\S+ )?(with|named|is|are|for) /i],
  ["wrongKind", /is not (a|an) .{0,20}(file|directory|folder)\b/i],
  ["needsUpdate", /too old|\boutdated\b|(needs?|requires?|install|use) (a |an )?(newer|later|more recent)|update (the app|little monkey|it) (first|to)|package built after/i],
  ["unsafePath", /\bsym(bolic )?links?\b|\bsymlink|\bescap(es?|ed)\b|\btraver(ses?|sal)\b|hidden paths?|absolute path/i],
  ["changed", /changed (since|while|during|before|after|under|on disk)|(?<!nothing )(has|have|was|were) (been )?(changed|modified|replaced|edited|updated)\b|\bstale\b|\bconcurrent(ly)?\b|\bconflict/i],
  ["notEqual", /(does|do|did|must) (not )?(exactly )?(match|equal)|\bmismatch(ed)?\b|\bdiffers?\b|(does|do) not belong|\binconsistent\b/i],
  ["needsApproval", /(needs?|requires?|without) .{0,40}\b(approval|confirmation|consent|permission|review)\b|not (been )?(approved|confirmed|reviewed)|\bunreviewed\b|permission request/i],
  ["badName", /may (only|not) (contain|start|end|use)|(contains?|containing|has|have) .{0,30}characters?\b|\bonly (lowercase )?letters\b|start with a (lowercase )?letter/i],
  ["refused", /\brejected\b|\brefus(ed|es|ing|al)\b|\bdeclined\b|\bdenied\b|\bblocked\b|\bprohibited\b|not (allowed|permitted|authori[sz]ed|trusted|enrolled|eligible)|\buntrusted\b/i],
  ["notSupported", /\bunsupported\b|not support|\bunknown\b|\bonly .{1,80} (is|are|can|may|works?|files?)\b|supports? only|cannot (accept|use|handle|be used|be combined|be mixed)|mutually exclusive|(does|do) not (allow|accept|offer|provide|know|speak)/i],
  ["notReady", /not (yet )?(been )?(ready|running|connected|loaded|started|initiali[sz]ed|enabled|configured|set up|open|attached|registered|signed in|paired|active|online|verified|finished|complete)\b|(is|are|was) (paused|closed|stopped|disabled|off|turned off|switched off|suspended|offline|locked|disconnected|busy)\b/i],
  ["ended", /\binterrupted\b|\bdisconnected\b|\bcrashed\b|(closed|ended|stopped|quit) (before|while|during|without|unexpectedly|early)|no longer alive/i],
  ["serverAnswer", /\bhttp (status )?(code )?\d{3}\b/i],
  ["partMissing", /\b(has|have|had|with|contains?|declares?|reports?|names?|found|there (is|are|was|were)) no\b|\black(s|ed|ing)?\b|\bmissing\b|\bwithout (a|an|any|its|the)\b|(does|do|did) not (have|exist|contain|include|name|declare|define|say|list|carry|specify)|^no |\bneeds? (a|an|the|its|at least|exactly|both|either|one|to)\b|\brequires? (a|an|the|its|at least|exactly|both|either|one)\b|\bomit(s|ted)\b/i],
  ["insideTheApp", /\boverflow(ed|s)?\b|\binvariant\b|\binternal(ly)? (error|inconsistent)|has no parent/i],
  ["notValid", /^(invalid|unsupported|unsafe|unexpected) |\bis (invalid|not valid|unsupported)\b|\bwas invalid\b|\bmust (be|not|contain|have|use|match|include|define|name)\b|\bcannot contain\b/i],
  ["unavailable", /\bis (currently |temporarily )?(unavailable|not available)\b/i],
  ["outOfRange", /out of (range|bounds)|\boutside (of )?(the|its|their|a)\b/i],
  ["notValid", /\b(invalid|unsafe|ambiguous)\b/i],
  // The core names the step that failed, and then what the system said about it.
  ["notRead", /^(read|open|inspect|stat|list|scan|load|locate|resolve|canonicalize) [a-z]|^(Read|Open|Inspect|List|Scan|Load) .+: /],
  ["notSaved", /^(create|write|save|store|publish|sync|flush|replace|persist|encode|serialize|copy|link|rename|move|append|record|protect|stage) [a-z]|^(Create|Write|Save|Store|Replace|Copy|Move) .+: /],
  ["notRemoved", /^(remove|delete|clear|clean|discard) [a-z]|^(Remove|Delete|Clear) .+: /],
  ["notStarted", /^(start|spawn|launch|run|bind|connect) [a-z]|^(Start|Launch|Run) .+: /],
];

/** A cause stands at the start of an error. Further on there may be a log, in which any of these words can occur. */
const LOOKED_AT = 400;

/** The key of the text that says why `text` failed, or `null` when no cause is recognised. */
export function causeOf(text: string): string | null {
  const start = text.replace(/^(Error: )+/, "").slice(0, LOOKED_AT);
  const found = CAUSES.find(([, pattern]) => pattern.test(start));
  return found ? `ErrorCause.${found[0]}` : null;
}

/** Every cause, for the check that each has a text. */
export const CAUSE_KEYS: readonly string[] = [...new Set(CAUSES.map(([cause]) => `ErrorCause.${cause}`))];
