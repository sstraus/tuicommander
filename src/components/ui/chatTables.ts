import { marked } from "marked";

/** Keep original bytes, including CRLF and pipe/inline syntax, rather than rebuilding cells. */
export function tableSources(source: string): string[] {
	const lines = source.match(/[^\r\n]*(?:\r\n|\r|\n|$)/g)?.filter(Boolean) ?? [];
	const normalized = lines.map((line) => line.replace(/\r\n?|\n/g, "\n"));
	const sources: string[] = [];
	let cursor = 0;
	marked.walkTokens(marked.lexer(source), (token) => {
		if (token.type !== "table") return;
		const wanted = token.raw
			.trimEnd()
			.split("\n")
			.map((line) => line.trim());
		for (let start = cursor; start < lines.length; start++) {
			const candidate = normalized
				.slice(start, start + wanted.length)
				.map((line) => line.replace(/^(?:\s*>[ \t]?)+/, "").trim());
			if (candidate.length !== wanted.length || !candidate.every((line, index) => line === wanted[index])) continue;
			let raw = lines.slice(start, start + wanted.length).join("");
			// The token owns its final newline, but not the following blank paragraph separator.
			if (!token.raw.endsWith("\n")) raw = raw.replace(/(?:\r\n|\r|\n)$/, "");
			sources.push(raw);
			cursor = start + wanted.length;
			return;
		}
		// Nested list tables omit indentation in the lexer. Keep the lexical Markdown,
		// never rendered cell text, if the container prefix prevents a direct match.
		sources.push(token.raw);
	});
	return sources;
}

export interface ChatTableActions {
	copy: (source: string) => void;
	open?: (source: string) => void;
}

const ICONS = {
	source:
		"M5.72 3.72a.75.75 0 0 1 1.06 1.06L3.56 8l3.22 3.22a.75.75 0 1 1-1.06 1.06L1.97 8.53a.75.75 0 0 1 0-1.06Zm4.56 0a.75.75 0 0 0-1.06 1.06L12.44 8l-3.22 3.22a.75.75 0 1 0 1.06 1.06l3.75-3.75a.75.75 0 0 0 0-1.06Z",
	copy: "M0 6.75C0 5.78.78 5 1.75 5h1.5a.75.75 0 0 1 0 1.5h-1.5a.25.25 0 0 0-.25.25v7.5c0 .14.11.25.25.25h7.5a.25.25 0 0 0 .25-.25v-1.5a.75.75 0 0 1 1.5 0v1.5A1.75 1.75 0 0 1 9.25 16h-7.5A1.75 1.75 0 0 1 0 14.25ZM5 1.75C5 .78 5.78 0 6.75 0h7.5C15.22 0 16 .78 16 1.75v7.5A1.75 1.75 0 0 1 14.25 11h-7.5A1.75 1.75 0 0 1 5 9.25Zm1.75-.25a.25.25 0 0 0-.25.25v7.5c0 .14.11.25.25.25h7.5a.25.25 0 0 0 .25-.25v-7.5a.25.25 0 0 0-.25-.25Z",
	open: "M3.75 2h3.5a.75.75 0 0 1 0 1.5h-3.5a.25.25 0 0 0-.25.25v8.5c0 .14.11.25.25.25h8.5a.25.25 0 0 0 .25-.25v-3.5a.75.75 0 0 1 1.5 0v3.5A1.75 1.75 0 0 1 12.25 14h-8.5A1.75 1.75 0 0 1 2 12.25v-8.5C2 2.78 2.78 2 3.75 2Zm6.85-.5h3.65a.25.25 0 0 1 .25.25V5.4a.25.25 0 0 1-.43.18l-1.24-1.25-3.23 3.23a.75.75 0 1 1-1.06-1.06l3.23-3.23-1.25-1.24a.25.25 0 0 1 .18-.43Z",
};

/** Presentation-only enhancement, scoped to the AI Chat renderer's opt-in. */
export function enhanceChatTables(container: HTMLElement, actions: ChatTableActions): () => void {
	const observers: ResizeObserver[] = [];
	for (const table of container.querySelectorAll<HTMLTableElement>("table[data-raw-table]")) {
		if (table.closest(".chat-table")) continue;
		const source = decodeURIComponent(table.dataset.rawTable ?? "");
		const wrapper = document.createElement("section");
		wrapper.className = "chat-table";
		const toolbar = document.createElement("div");
		toolbar.className = "chat-table-actions";
		toolbar.setAttribute("role", "group");
		toolbar.setAttribute("aria-label", "Table actions");
		const viewport = document.createElement("div");
		viewport.className = "chat-table-scroll";
		viewport.tabIndex = 0;
		viewport.setAttribute("role", "region");
		viewport.setAttribute("aria-label", "Table, scroll horizontally when needed");
		const hint = document.createElement("div");
		hint.className = "chat-table-hint";
		hint.textContent = "Scroll horizontally to see all columns →";
		hint.hidden = true;
		const raw = document.createElement("pre");
		raw.className = "chat-table-source";
		raw.textContent = source;
		raw.hidden = true;
		const button = (label: string, icon: string, click: () => void) => {
			const element = document.createElement("button");
			element.type = "button";
			element.setAttribute("aria-label", label);
			element.dataset.tooltip = label;
			element.dataset.tooltipAlign = "right";
			const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
			for (const [name, value] of Object.entries({
				width: "12",
				height: "12",
				viewBox: "0 0 16 16",
				fill: "currentColor",
			}))
				svg.setAttribute(name, value);
			svg.setAttribute("aria-hidden", "true");
			const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
			path.setAttribute("d", icon);
			svg.append(path);
			element.append(svg);
			element.addEventListener("click", click);
			toolbar.append(element);
			return element;
		};
		const toggle = button("Markdown", ICONS.source, () => {
			const showingSource = toggle.getAttribute("aria-pressed") !== "true";
			toggle.setAttribute("aria-pressed", String(showingSource));
			raw.hidden = !showingSource;
			viewport.hidden = showingSource;
			hint.hidden = showingSource || viewport.scrollWidth <= viewport.clientWidth + 1;
		});
		toggle.setAttribute("aria-pressed", "false");
		button("Copy as Markdown", ICONS.copy, () => actions.copy(source));
		if (actions.open) button("Open as document", ICONS.open, () => actions.open?.(source));
		table.before(wrapper);
		wrapper.append(toolbar, viewport, hint, raw);
		viewport.append(table);
		const rows = Array.from(table.rows);
		let longColumns = 0;
		for (let column = 0; column < (rows[0]?.cells.length ?? 0); column++) {
			const cells = rows.map((row) => row.cells[column]).filter(Boolean);
			const short = cells.every((cell) => (cell.textContent?.trim().length ?? 0) <= 18);
			if (!short) longColumns++;
			for (const cell of cells) {
				cell.classList.add(short ? "chat-table-short" : "chat-table-long");
				if (/^P[0-4]$/.test(cell.textContent?.trim() ?? "")) {
					const badge = document.createElement("span");
					badge.className = "chat-table-priority";
					badge.textContent = cell.textContent;
					cell.replaceChildren(badge);
				}
			}
		}
		if (longColumns > 1) table.classList.add("chat-table-wide");
	}
	// Existing committed segments survive streaming ticks: reconnect their observers too.
	for (const wrapper of container.querySelectorAll<HTMLElement>(".chat-table")) {
		const viewport = wrapper.querySelector<HTMLElement>(".chat-table-scroll")!;
		const table = viewport.querySelector("table")!;
		const hint = wrapper.querySelector<HTMLElement>(".chat-table-hint")!;
		const measure = () => {
			hint.hidden = viewport.hidden || viewport.scrollWidth <= viewport.clientWidth + 1;
		};
		if (typeof ResizeObserver !== "undefined") {
			const observer = new ResizeObserver(measure);
			observer.observe(viewport);
			observer.observe(table);
			observers.push(observer);
		}
		measure();
	}
	return () => {
		for (const observer of observers) observer.disconnect();
	};
}
