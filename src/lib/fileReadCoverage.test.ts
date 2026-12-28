import { describe, expect, it } from 'vitest';
import { FileReadCoverage } from './fileReadCoverage';

const part = (first: number, last: number, total: number, note = '.') =>
  `${first}\tx\n${last}\ty\n[Showing lines ${first}-${last} of ${total}${note}]`;

describe('FileReadCoverage', () => {
  it('accepts a result that left nothing out', () => {
    expect(new FileReadCoverage().record('a', '1\tone\n2\ttwo\n')).toBe(true);
    expect(new FileReadCoverage().record('a', '[The file is empty.]')).toBe(true);
  });

  it('does not accept part of a file as the file', () => {
    expect(new FileReadCoverage().record('a', part(1, 10, 300))).toBe(false);
  });

  it('accepts parts once they cover every line, in any order', () => {
    const coverage = new FileReadCoverage();
    expect(coverage.record('a', part(2001, 2400, 2400))).toBe(false);
    expect(coverage.record('a', part(1, 900, 2400, '; the size limit for one read was reached. Continue with start_line=901.'))).toBe(false);
    expect(coverage.record('b', part(901, 2000, 2400))).toBe(false);
    expect(coverage.record('a', part(850, 2000, 2400))).toBe(true);
  });

  it('starts again when the file changed length between reads', () => {
    const coverage = new FileReadCoverage();
    expect(coverage.record('a', part(1, 100, 200))).toBe(false);
    expect(coverage.record('a', part(101, 201, 201))).toBe(false);
  });

  it('is not fooled by a repeated read or by text inside the file', () => {
    const coverage = new FileReadCoverage();
    expect(coverage.record('a', part(1, 10, 300))).toBe(false);
    // What a second, identical read is replaced with.
    expect(coverage.record('a', '{"already_exposed":true,"tool":"read_file","path":"a"}')).toBe(false);
    // The file's own text imitates the note, but always behind a line number.
    expect(coverage.record('a', '1\t[Showing lines 1-300 of 300.]\n[Showing lines 1-1 of 300.]')).toBe(false);
  });
});
