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
 *
 * Texts of the app that are translated already pass here too. So a pattern
 * must not fit another language: "No se puede" is not "no such", and "Error"
 * is a Spanish word.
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
  ["keychain", /(?<!\b(di|ke|dari|akses) )(keychain|keyring)|secret service/i],
  ["diskFull", /no space left|disk (is )?full|not enough (disk )?space|\benospc\b|os error (28|112)\b/i],
  ["outOfMemory", /out of memory|cannot allocate memory|(insufficient|not enough) memory|more (ram|memory) than|failed to allocate|os error 12\b/i],
  ["readOnly", /read-only file ?system|\berofs\b|os error 30\b/i],
  ["addressInUse", /address (is )?already in use|\beaddrinuse\b|port \S+ is (already )?in use|os error (98|48|10048)\b/i],
  ["microphone", /notallowederror|microphone .{0,40}(denied|not allowed|refused)|(denied|refused) .{0,40}microphone/i],
  ["noPermission", /permission denied|access is denied|operation not permitted|\b(eacces|eperm)\b|os error (1|5|13)\b/i],
  ["nothingAnswers", /connection refused|actively refused|\beconnrefused\b|os error (61|111|10061)\b/i],
  ["unknownServer", /dns error|dns (resolution|returned)|lookup address|name or service not known|no such host|\benotfound\b|getaddrinfo/i],
  ["certificate", /certificate|tls handshake|unknownissuer/i],
  ["timedOut", /timed? ?out|deadline (has )?(elapsed|exceeded)|\betimedout\b|did not .{0,40}(in time|within \d)/i],
  ["serverTrouble", /internal server error|bad gateway|service unavailable|overloaded|\b(http|status|error)\D{0,12}5\d\d\b/i],
  ["noConnection", /error sending request|failed to fetch|networkerror|network (is )?(unreachable|error|down)|connection (was )?(reset|aborted|closed|lost)|(failed|unable|could not|cannot) (to )?(reach|connect)|unreachable|\b(econnreset|enetunreach|ehostunreach)\b|connection .{0,30}(is |was )?(broken|failed)|closed the (connection|session|protocol session)|lost its connection/i],
  ["modelMissing", /model .{0,80}(not found|does not exist|not (currently )?installed|no longer (available|installed)|not been downloaded)/i],
  ["pageMissing", /\b(http|status|error)\D{0,12}404\b|404 not found/i],
  ["databaseBusy", /database is locked|sqlite_busy/i],
  ["restartApp", /\bpoisoned\b/i],
  ["appData", /app(lication)?[ -]?data/i],
  ["clock", /system (clock|time) (is|exceeds)|clock (is )?(beyond|before|precedes)/i],
  ["programMissing", /command not found|program not found|(is|was) not installed|executable (file )?not found|not recognized as an internal/i],
  ["fileMissing", /no such file or directory|cannot find the (file|path)|(file|path|folder|directory) not found|\benoent\b|os error [23]\b/i],
  ["noRepository", /not a git repository/i],
  ["onlyHere", /(is|are) only (available|supported)|(available|supported) only (on|for)|not (available|supported|implemented) on this|requires (macos|windows|linux|apple silicon)|is a macos feature|\bruns? (only )?on .{1,40}\bonly\b|\bonly runs on\b|requires the desktop app/i],
  ["signature", /signature .{0,30}(invalid|failed|mismatch|not match)|(checksum|digest|hash) (mismatch|does not match)/i],
  ["expired", /\bexpired\b/i],
  ["tooLarge", /too large|\bexceed(s|ed)?\b|(is )?larger than|too (many (?!requests)|long|deep|big)|(at most|more than|no more than|up to) \d|limit (is |was |has been )?reached|reached the .{0,20}limit|\bbudget\b|budget_exceeded|\bceiling\b|\bexceeding\b|\blimited to \d|\b(over|above) the .{0,30}(limit|maximum)|longer than|supports? (at most|up to)|\b(is|inbox|history) full\b|\bexhausted\b|more than .{0,40}(accepts?|allowed|expected|limit|can hold)/i],
  ["tooSmall", /too (short|small|few)|at least \d|fewer than \d/i],
  ["alreadyRunning", /already (running|in progress|being|active|pending|started|open|downloading)|wait (for|until) |\b(is|are) (still )?(running|working|controlling|pending|active in)\b/i],
  ["alreadyThere", /already (exists|installed|there|present)|would overwrite|file exists|\beexist\b/i],
  ["twice", /\bduplicated?\b|\btwice\b|more than once|\bcollid(es?|ing)\b|\bcollision\b|must be unique|^there are two\b|^two .{1,20} both\b|\bidentical\b|\bis already an? |already (registered|used|taken|claimed|bound|connected|listed|has|have|contains)\b/i],
  ["gone", /no longer (exists|present|available|installed|valid|loaded|attached)|disappeared/i],
  ["entryMissing", /(cannot|can't|must not|may not) be (empty|blank)|must be non-empty|\bis (required|empty|missing)\b|requires a non-empty|^(enter|add|paste) |^describe (the|a|an|what|how|why|your|this)\b/i],
  ["choiceMissing", /^(select|choose|pick|open|generate|review|approve|create|prepare) .+ (first|before )|^(select|choose|pick) (a|an|at least one|the) |^(stop|unlock|lock|archive|switch|declare|install|push|load|configure|confirm|record|start|set up|fix|propose|submit|type|read) .{0,120}\b(first|before)\b|^(confirm|declare|record|type|propose) (that|who|the|explicit|execution) |\bbefore (cleanup|archiving|deleting|using)\b|uncommitted changes|reconciliation required|requires reconciliation|manual review required|\breconnect this\b/i],
  ["secretInside", /(contains?|holds?|with|has) (a |an )?(name or a )?(private key|secret|credential|password)/i],
  ["mainWindow", /\bonly (be \w+ )?(from|in) the main window|\bin the main window\b|from the main window/i],
  ["badAddress", /invalid .{0,40}url|url has no (host|port)|relative url without a base|must (start with|use) https?:/i],
  ["emptyAnswer", /returned (no|an empty|(an? )?(\w+ )?(invalid|unusable|incomplete|unexpected|malformed|truncated|unsupported|wrong))\b|(empty|invalid|unexpected|malformed) (response|reply|answer)|(response|reply|answer|stream) .{0,20}(contains? no|has no|had no|ended|was empty|is empty)|did not (return|answer|reply|respond)/i],
  ["badData", /expected value at line|unexpected (token|end of)|not (a )?valid (json|yaml|csv)|must be valid json|invalid json|corrupt|malformed|truncated|incomplete|unreadable|(is |are |was )?not (valid )?(json|yaml|utf-?8|base64|an? (json )?(object|array|number|list))\b|^(decode|parse|deserialize) |(failed|could not|cannot) (to )?(parse|decode|deserialize)/i],
  ["programStopped", /exited|exit (code|status)|terminated by signal|broken pipe/i],
  ["notStarted", /(failed|could not|cannot|unable) (to )?(start|spawn|run|launch|initialize)/i],
  ["notSaved", /(failed|could not|cannot|unable) (to )?(save|write|create|store|publish|persist|finalize|serialize|encode|stage|protect)/i],
  ["notRemoved", /(failed|could not|cannot|unable) (to )?(remove|delete|clear|unload)/i],
  ["notRead", /(failed|could not|cannot|unable) (to )?(read|open|load|inspect|stat|list|resolve|canonicalize|access)/i],
  ["notFound", /\bnot found\b|(was|were|could not be) found|^unknown |^no such |^no \S+ (\S+ )?(with|named|is|are|for) |(could not|couldn't|cannot|can't) (find|be found)|\bis absent\b|\b(is|are|was) not (present )?in (the|your|this|that)\b/i],
  ["wrongKind", /is not (a|an) .{0,20}(file|directory|folder)\b|not a (regular )?file\b|is a directory\b|must both be directories|neither a (regular )?file/i],
  ["needsUpdate", /too old|\boutdated\b|(needs?|requires?|install|use) (a |an )?(newer|later|more recent)|update (the app|little monkey|it) (first|to)|package built after|\bnewer (\w+ ){0,3}(format|version|than this)|\bis newer than\b|speaks (protocol )?\S+[,;]? |predates|(needs?|requires?) macos \d/i],
  ["unsafePath", /\bsym(bolic )?links?\b|\bsymlink|\bescap(es?|ed)\b|\btraver(ses?|sal)\b|hidden paths?|absolute path|\bis absolute$/i],
  ["changed", /changed (since|while|during|before|after|under|on disk)|(?<!nothing )(has|have|was|were) (been )?(changed|modified|replaced|edited|updated)\b|\bstale\b|\bconcurrent(ly)?\b|\bconflict(s|ing|ed)?\b/i],
  ["notEqual", /(does|do|did|must) (not )?(exactly )?(match|equal)|\bmismatch(ed)?\b|\bdiffers?\b|(does|do) not belong|\binconsistent\b|\bdisagrees?\b|\bincompatible\b|\bexpect(s|ed) .{1,80}[,;] (got|found|but)\b|belongs? to (a )?(different|another)|\b(names?|bound to|points to|for|from|by|with|than) .{0,20}\b(a |an )?(different|another|other)\b|not the exact|no longer (match(es)?|reproduces?)|different from|\bexpects \S+/i],
  ["needsApproval", /(needs?|requires?|without) .{0,40}\b(approval|confirmation|consent|permission|review)\b|not (been )?(approved|confirmed|reviewed)|\bunreviewed\b|permission request/i],
  ["badName", /may (only|not) (contain|start|end|use)|(contains?|containing|has|have) .{0,30}characters?\b|\bonly (lowercase )?letters\b|start with a (lowercase )?letter/i],
  ["refused", /\brejected\b|\brefus(ed|es|ing|al)\b|\bdeclined\b|\bdenied\b|\bblocked\b|\bprohibited\b|not (allowed|permitted|authori[sz]ed|trusted|enrolled|eligible)|\buntrusted\b/i],
  ["notSupported", /\bunsupported\b|not support|\bunknown\b|\bonly .{1,80} (is|are|can|may|works?|files?)\b|supports? only|\bsupports? .{1,80}\bonly\b|cannot (accept|use|handle|be used|be combined|be mixed)|mutually exclusive|(does|do) not (allow|accept|offer|provide|know|speak)/i],
  ["notReady", /not (yet )?(been )?(ready|running|connected|loaded|started|initiali[sz]ed|enabled|configured|set up|open|attached|registered|signed in|paired|active|online|verified|finished|complete)\b|(is|are|was) (paused|closed|stopped|disabled|off|turned off|switched off|suspended|offline|locked|disconnected|busy)\b/i],
  ["ended", /\binterrupted\b|\bdisconnected\b|\bcrashed\b|(closed|ended|stopped|quit) (before|while|during|without|unexpectedly|early)|no longer alive/i],
  ["serverAnswer", /\bhttp (status )?(code )?\d{3}\b|\breturned (an error|[45]\d\d)\b/i],
  ["partMissing", /\b(has|have|had|with|contain(s|ed)?|declares?|report(s|ed)?|names?|found|there (is|are|was|were)) no\b|\black(s|ed|ing)?\b|\bmissing\b|\bwithout (a|an|any|its|the)\b|(does|do|did) not (have|exist|contain|include|name|declare|define|say|list|carry|specify)|^no (?!(se|hay|es|son|est[aá]n?|fue|puedes?|pued[eo]n?|tienes?|tengo|existen?|encontrad\w+|disponible|m[aá]ximo|mostrar|seu|sua|hace|ha|han|hubo|ten[ií]a|usar|guardar|le|lo|la|los|las|te|me|nos|más|ya|admit\w+|inclu\w+|s[eé]|debe\w*|permit\w+|requiere|necesit\w+|configurad\w+|instalad\w+|conectad\w+|iniciad\w+|compatible|verificad\w+|coincide\w*|hizo|alcanz\w*|eleg\w*|contien\w*|cambi\w*|tod[ao]s?|hab[ií]a|respond\w+|activ\w+)(?![a-z]))|\bneeds?\b|\brequires?\b(?! must)|\bbut no\b|\bomit(s|ted)\b/i],
  ["tooLate", /\balready (been )?(decided|terminal|cleaned|sent|invoked|finished|over)\b|\bnot (awaiting|queued)\b|no longer (queued|pending|current|be edited|has a pending)|\bcannot (move|return) .{0,40}\b(from|to)\b/i],
  ["notTogether", /\bcannot (also|both|mix|combine|be both|supply|depend on itself)\b|^(use|choose|either) .*\b(either|or)\b|\bnot both\b|\bexactly one of\b|\binstead of\b|\btogether\b|\bboth .{1,40} and\b.*\bmust\b/i],
  ["checkFailed", /(verification|validation|integrity|authentication tag|digest|signature|provenance|crc|assertion|policy|constraints?) .{0,30}\b(failed|check)\b|\bfailed (its|their|size|sha|integrity|verification|validation|protocol|closed)\b|\bviolates?\b|(?<!non-)\brevoked\b|cannot be proven|not signed\b|not issued\b|bad magic|does not start with/i],
  ["nothingMade", /\b(produced|wrote|carried|exposed|returned|decoded to) no\b|\bwithout writing\b|(did|could) not (produce|expose|write|assemble|deliver|be made)|\bwas empty\b|wrote an empty/i],
  ["insideTheApp", /\boverflow(ed|s)?\b|\binvariant\b|\binternal(ly)? (error|inconsistent)|has no parent/i],
  ["notValid", /^(invalid|unsupported|unsafe|unexpected) |\bis (invalid|not valid|unsupported)\b|\bwas invalid\b|\bmust (be|not|contain|have|use|match|include|define|name)\b|\bcannot contain\b/i],
  ["unavailable", /\bis (currently |temporarily )?(unavailable|not available)\b/i],
  ["outOfRange", /out of ((safe )?bounds|range)|\boutside\b|\bbetween \d+ and \d|\bbetween (one|two) and\b|(above|below|past|beyond) (its|the|a)\b|\b(requires|supports) \d+[-.–]+\d|\bimplausibl[ey]\b/i],
  ["notValid", /\b(invalid|unsafe|ambiguous|negative|non-?finite|not finite|noncanonical|not canonical|cyclic|undeclared|unrecognized)\b|\b(cannot be|or) zero\b|zero or\b|\bcycle\b|wrong (type|kind|length)|\bnot normalized\b/i],
  // The core names the step that failed, and then what the system said about it.
  ["notRead", /^(read|open|inspect|reinspect|stat|list|scan|load|locate|resolve|canonicalize|seek|tail|watch|verify|query|probe|discover) [A-Za-z]|^(Read|Open|Inspect|List|Scan|Load|Demux) .+: /],
  ["notSaved", /^(create|write|save|store|publish|sync|flush|replace|persist|encode|serialize|copy|link|rename|move|append|record|protect|stage|secure|commit|finalize|set) [A-Za-z]|^(Create|Write|Save|Store|Replace|Copy|Move|Flush|Sync|Activate) .+: /],
  ["notRemoved", /^(remove|delete|clear|clean|discard|prune|unload) [A-Za-z]|^(Remove|Delete|Clear) .+: /],
  ["notStarted", /^(start|spawn|launch|run|bind|connect) [A-Za-z]|^(Start|Launch|Run|Initialize) .+: /],
  // What is left says at least that it failed, and how: in a request, for good, or just so.
  ["notRemoved", /\b(failed|could not|cannot|unable) (to )?(discard|clean|kill|release|garbage-collect)/i],
  ["notSaved", /\b(failed|could not|cannot|unable) (to )?(copy|sync|flush|commit|append|record|replace|restore|back up|install|activate|move|keep|remember|link|prepare|secure|recreate|compress|snapshot|make|add|mark|acknowledge|persist)|\bcould not be (persisted|recorded|created|put|changed|set up|made)/i],
  ["notRead", /\b(failed|could not|cannot|unable) (to )?(scan|query|probe|look|verify|fingerprint|canonicali[sz]e|snapshot|compute|identify)|(could not|cannot) be (read|resolved|identified|enumerated|searched|shown|served)|not (readable|accessible)|no longer readable/i],
  ["requestFailed", /(request|fetch|download|exchange|refresh|revocation|discovery|response|http client|url|stream|poll|submit|relay|probe|callback) .{0,60}(failed|error|not)\b|^(http|local|poll|submit|download|build) .*(request|response|client|job|stream|model|workflow)\b|\b(reported|returned): /i],
  ["changed", /\b(snapshot|size|state|name|id|identity|version|lease|audio|extraction|extractor|stream) (has )?chang(ed|es)\b|\bwas invalidated\b|\brepeatedly\b|\bchanged (in|or)\b|(refresh|review)( the \w+)? (and|before|again)/i],
  ["twice", /\breused\b/i],
  ["entryMissing", /\bare (required|empty)\b/i],
  ["notEqual", /[,;] expected\b|\bfor expected\b|\bother than\b|\bowned by\b|\bbelongs? to\b|\bworked on different\b|\bpinned to\b|\bfound \S+$|\breturned \S+ (vectors|embeddings) for\b/i],
  ["badData", /\b(unexpected(ly)?|mixed|oversized|impossible values?|trailing|unfinished|dangling|unsubstituted|unclosed|blank|macros|arrived (before|after)|appears on|overlaps|non-(utf-?8|text|object|audio|local|sse|loop)\w*)\b/i],
  ["unavailable", /(\b|_)unavailable\b/i],
  ["ended", /\b(worker|process|recognition|runtime) .{0,20}(stopped|ended|restarted)\b/i],
  ["programStopped", /finished with (status|code)/i],
  ["tooLarge", /\b(\w+ )?(is|are) \S+ (bytes|characters)\b|^too (far|many)\b|\bexpands beyond\b|shorter than/i],
  ["somethingElse", /\b(is|are|was|were) not (a|an|the|one of|on|from|inside|associated|part|declared|cached|assigned|named|scoped|bound|safe|text|serializable|runnable|mutable|the size|boolean)\b|^not (a|an) \w|^That is not\b|\bhas to be\b|\bsomething else\b|\bmust (reference|remain|stay|uniquely|cover|end|start|set|advance|decode|declare|support|also|both|already|still|retain|bind|resolve|snapshot|advertise|provide|exactly|only|uniquely)\b|\brather than\b|\bnot (a|an) .{1,40}$|^(use|set|list|submit|select|choose|start) (a|an|at|one|both|\w*[\d_]\S*) |\bexpected an? /i],
  ["notPossible", /\b(cannot|can't|can never|can only|may only|may never|may not|can no longer|no longer (permits|supports)|read-only|not possible|only \w+ (on|in|from|for|by)|forbids?|frozen|reserved|only)\b/i],
  ["didNotWork", /^(send|subscribe|close|clone|derive|register|cancel|terminate|kill|timestamp|claim|stream|rewind) \w|\bfail(ed|s|ure|ures)?\b|\b(could|did|does|do|was|were|is|are|has|have) ?(not|n't)\b|\w+n't\b|\b(an|the|this|page|stream|unknown|reported|with) error\b|\berror (from|while|when|was|occurred|code|\d)|\bunable\b|\bpanicked\b|\blost\b|\bno longer\b/i],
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
