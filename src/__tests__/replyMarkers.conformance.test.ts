import { describe, expect, it } from "vitest";
import cases from "../../src-tauri/crates/tuic-terminal/src/reply_marker_cases.json";
import { answerMarkerOffset, INTENT_HIGHLIGHT_RE, SUGGEST_ANCHOR_RE } from "../components/Terminal/suggestOverlay";
import { projectChatProtocolText } from "../utils/replyMarkers";
import { stripAnswerMarkers, stripChatAnswerMarkers } from "../utils/stripAnswerMarkers";

describe("reply marker conformance", () => {
	// Catches: numbered-list/small-circle answers and bracketed markers drifting among consumers.
	it("projects the common corpus in every remaining frontend consumer", () => {
		for (const test of cases) {
			const projected = projectChatProtocolText(test.input);
			expect.soft(projected.intent, test.name).toEqual(test.intent);
			expect.soft(projected.suggestions, test.name).toEqual(test.suggestions);
			expect.soft(stripAnswerMarkers(test.input), test.name).toBe(test.markerless);
			expect.soft(stripChatAnswerMarkers(projected.body), test.name).toBe(test.chatBody);
			expect.soft(INTENT_HIGHLIGHT_RE.test(test.input), test.name).toBe(test.intent !== null);
			if (test.suggestions.length) expect.soft(SUGGEST_ANCHOR_RE.test(test.input), test.name).toBe(true);
			if ("answerPrefix" in test) {
				expect.soft(answerMarkerOffset(test.input), test.name).toBe(test.answerPrefix!.length);
			}
		}
	});
});
