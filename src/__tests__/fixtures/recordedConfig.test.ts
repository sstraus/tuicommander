import { expect, it } from "vitest";
import { recordedConfig } from "./recordedConfig";

// Catches: a hand-written config fake that keeps passing after the backend renamed or dropped a field.
it("rejects an override for a field the recorded reply no longer has", () => {
	expect(recordedConfig({ ai_chat_sessions: { root: "s1" } }).ai_chat_sessions).toEqual({ root: "s1" });
	const { ai_chat_sessions: _renamed, ...changedShape } = recordedConfig();
	expect(() => recordedConfig({ ai_chat_sessions: {} }, changedShape)).toThrow(/ai_chat_sessions/);
});
