/**
 * Whether an agent's `read_file` calls have, between them, returned every line
 * of a file.
 *
 * One successful `read_file` used to prove that the whole file reached the
 * model. It no longer does: a call can ask for a range, and a long file comes
 * back in parts. Anything that treats "was read" as evidence — the
 * Issue-to-PR review gate does — has to ask this instead.
 *
 * It reads the shape `file_tools.rs` gives a result: every line of the file is
 * numbered, and only an unnumbered last line says that something was left out.
 * Text inside the file is always behind a line number, so a file cannot claim
 * its own coverage.
 */
const PARTIAL_READ_NOTE = /(?:^|\n)\[Showing lines (\d+)-(\d+) of (\d+)[.;][^\n]*\]$/;
const NUMBERED_LINE = /^\d+\t/;
const EMPTY_FILE_NOTE = '[The file is empty.]';

export class FileReadCoverage {
  private readonly ranges = new Map<string, { total: number; shown: [number, number][] }>();

  /** Adds one successful result, and returns whether `path` is now covered. */
  record(path: string, result: string): boolean {
    if (result === EMPTY_FILE_NOTE) return true;
    // Anything else — such as the "identical result already returned" note a
    // repeated read is replaced with — shows no lines, so it proves nothing.
    if (!NUMBERED_LINE.test(result)) return false;
    const note = PARTIAL_READ_NOTE.exec(result);
    if (!note) return true;

    const [first, last, total] = note.slice(1).map(Number);
    let known = this.ranges.get(path);
    // A different length means the file changed: earlier parts are of a file
    // that no longer exists.
    if (!known || known.total !== total) {
      known = { total, shown: [] };
      this.ranges.set(path, known);
    }
    known.shown.push([first, last]);
    known.shown.sort((a, b) => a[0] - b[0]);
    let covered = 0;
    for (const [start, end] of known.shown) {
      if (start > covered + 1) return false;
      covered = Math.max(covered, end);
    }
    return covered >= total;
  }
}
