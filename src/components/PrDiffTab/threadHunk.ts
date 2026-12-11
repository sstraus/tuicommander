/** One displayed line of a review-thread diff hunk. */
export interface HunkRow {
	kind: "add" | "del" | "ctx";
	/** Line number on the side the row belongs to: new side for add/ctx, old side for del. */
	number: number | null;
	text: string;
}

/** Lines of context shown before the hunk is expanded. */
export const HUNK_TAIL_LINES = 4;

const HEADER = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/**
 * Parse the hunk GitHub stores with a review comment. It ends at the commented
 * line, so the last rows are the code the thread is about.
 */
export function parseHunk(hunk: string): HunkRow[] {
	const lines = hunk.split("\n");
	const header = HEADER.exec(lines[0] ?? "");
	let oldNo = header ? Number(header[1]) : null;
	let newNo = header ? Number(header[2]) : null;
	const rows: HunkRow[] = [];
	for (const line of header ? lines.slice(1) : lines) {
		if (line.startsWith("\\")) continue; // "\ No newline at end of file"
		const mark = line[0];
		const text = line.slice(1);
		if (mark === "+") {
			rows.push({ kind: "add", number: newNo, text });
			if (newNo !== null) newNo++;
		} else if (mark === "-") {
			rows.push({ kind: "del", number: oldNo, text });
			if (oldNo !== null) oldNo++;
		} else {
			rows.push({ kind: "ctx", number: newNo, text });
			if (newNo !== null) newNo++;
			if (oldNo !== null) oldNo++;
		}
	}
	return rows;
}
