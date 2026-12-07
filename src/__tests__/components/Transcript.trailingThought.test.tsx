// @vitest-environment jsdom
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeAll, expect, it } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import type { AcpTranscriptEntry } from "../../stores/acpTranscript";

beforeAll(async () => {
	const { activityStore } = await import("../../stores/activityStore");
	await activityStore.hydrate();
});
afterEach(cleanup);

const user: AcpTranscriptEntry = { id: "e1", kind: "user", text: "Read the filter" };
const thought: AcpTranscriptEntry = { id: "e2", kind: "thought", text: "Planning the read." };
const answer: AcpTranscriptEntry = { id: "e3", kind: "agent", text: "One filter is active." };

// Catches: the terminal Chat view showing a trailing "Thinking" row next to
// "Working…", two indicators for the same running turn.
it("hides a trailing thought while the turn works and shows it once the turn moves on", () => {
	const [entries, setEntries] = createSignal<AcpTranscriptEntry[]>([user, thought]);
	const [busy, setBusy] = createSignal(true);
	const { container, getByText } = render(() => (
		<Transcript entries={entries} busy={busy} busyLabel="Working…" emptyMessage="Ready" observeToolDuration={false} />
	));
	const disclosures = () => container.querySelectorAll(".reasoningDisclosure").length;
	expect(getByText("Working…")).toBeTruthy();
	expect(disclosures()).toBe(0);

	setEntries([user, thought, answer]);
	expect(disclosures()).toBe(1);

	setEntries([user, thought]);
	setBusy(false);
	expect(disclosures()).toBe(1);
});
