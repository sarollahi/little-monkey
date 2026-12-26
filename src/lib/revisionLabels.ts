import "./i18n/settingsTexts";

type Translate = (key: string, vars?: Record<string, string | number>) => string;

/** What a stored label says happened. The history keeps the words of the version
 * that wrote it, so they are matched here and not turned into codes. */
const ACTIONS = new Map([
  ["Saved", "RevisionLabels.saved"],
  ["Edited", "RevisionLabels.edited"],
  ["Restored", "RevisionLabels.restored"],
  ["Remembered", "RevisionLabels.remembered"],
  ["Turned on", "RevisionLabels.turnedOn"],
  ["Turned off", "RevisionLabels.turnedOff"],
  ["Pinned", "RevisionLabels.pinned"],
  ["Unpinned", "RevisionLabels.unpinned"],
  ["Expiry changed", "RevisionLabels.expiryChanged"],
  ["Expired facts deleted", "RevisionLabels.expiredDeleted"],
  ["Duplicates merged", "RevisionLabels.duplicatesMerged"],
  ["Merged", "RevisionLabels.merged"],
  ["Merge undone", "RevisionLabels.mergeUndone"],
  ["Forgotten", "RevisionLabels.forgotten"],
  ["All facts forgotten", "RevisionLabels.allForgotten"],
  ["Imported", "RevisionLabels.imported"],
  ["Before the first change", "RevisionLabels.beforeFirstChange"],
]);

/** A revision's label in the reader's language. One nobody knows, such as a
 * label from a newer version, is shown as it is. */
export function revisionLabel(t: Translate, label: string): string {
  const action = ACTIONS.get(label);
  if (action) return t(action);
  const version = /^Saved v(\d+)$/.exec(label);
  if (version) return t("RevisionLabels.savedVersion", { version: version[1] });
  const source = /^Branched from r(\d+)$/.exec(label);
  if (source) return t("RevisionLabels.branchedFrom", { revision: source[1] });
  const detailed = /^(Edited) (.+)$/s.exec(label) ?? /^([^:]+): (.+)$/s.exec(label);
  const detailedAction = detailed && ACTIONS.get(detailed[1]);
  return detailedAction ? `${t(detailedAction)}: ${detailed[2]}` : label;
}
