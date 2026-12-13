export type DiffLine =
  | { kind: "context"; old: number; new: number; text: string }
  | { kind: "add"; new: number; text: string }
  | { kind: "del"; old: number; text: string };

export interface Hunk {
  /** The `@@ -a,b +c,d @@ context` line. */
  header: string;
  lines: DiffLine[];
  /** The first line the hunk touches on each side, and the line after it. */
  oldStart: number;
  newStart: number;
  oldEnd: number;
  newEnd: number;
}

export interface ParsedDiff {
  hunks: Hunk[];
  binary: boolean;
  /** Notes such as "rename from …" or "new file mode …". */
  notes: string[];
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

/** Parses git's unified diff of a single file. */
export function parseDiff(text: string): ParsedDiff {
  const out: ParsedDiff = { hunks: [], binary: false, notes: [] };
  let hunk: Hunk | null = null;
  let oldNo = 0;
  let newNo = 0;

  for (const line of text.split("\n")) {
    const m = HUNK.exec(line);

    if (m) {
      if (hunk) Object.assign(hunk, { oldEnd: oldNo, newEnd: newNo });
      // An empty side ("-5,0") names the line before the change.
      oldNo = Number(m[1]) + (m[2] === "0" ? 1 : 0);
      newNo = Number(m[3]) + (m[4] === "0" ? 1 : 0);
      hunk = { header: line, lines: [], oldStart: oldNo, newStart: newNo, oldEnd: oldNo, newEnd: newNo };
      out.hunks.push(hunk);
      continue;
    }

    if (!hunk) {
      if (line.startsWith("Binary files")) out.binary = true;
      else if (/^(rename|copy) (from|to) |^(new|deleted) file mode|^similarity index/.test(line)) out.notes.push(line);
      continue;
    }

    if (line.startsWith("+")) hunk.lines.push({ kind: "add", new: newNo++, text: line.slice(1) });
    else if (line.startsWith("-")) hunk.lines.push({ kind: "del", old: oldNo++, text: line.slice(1) });
    else if (line.startsWith(" ")) hunk.lines.push({ kind: "context", old: oldNo++, new: newNo++, text: line.slice(1) });
    // "\ No newline at end of file" and the trailing empty line are skipped.
  }

  if (hunk) Object.assign(hunk, { oldEnd: oldNo, newEnd: newNo });

  return out;
}
