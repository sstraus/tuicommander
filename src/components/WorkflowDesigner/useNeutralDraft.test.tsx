import { render, screen, waitFor } from "@solidjs/testing-library";
import { expect, it } from "vitest";
import { registerTauriCommand } from "../../__tests__/mocks/tauri";
import { blankDefinition } from "./neutralClient";
import { useNeutralDraft } from "./useNeutralDraft";

// Catches: the publication boundary's actionable refusal being replaced by a generic editor error.
it.each([
	'host handler host.model@1 refused: model unavailable: exact isolated runtime/profile required; request.profile is empty (configured runtime "workflow"); set profile, model and effort in this activity\'s request [activity "review-set", instance 0]',
	'host handler host.model@1 refused: model unavailable: exact isolated runtime/profile required; request.profile "other-profile" does not match configured runtime "workflow"; set profile, model and effort in this activity\'s request [activity "verify-set", instance 1]',
])("preserves the publication refusal in the editor error: %s", async (message) => {
	registerTauriCommand("workflow_neutral_action", async (args) => {
		const { action } = (args as { action: { action: string } }).action;
		if (action === "catalog") {
			return {
				type: "catalog",
				value: { activities: [], latest_activities: [], metanodes: [], unreadable_metanodes: [] },
			};
		}
		if (action === "list_drafts") return { type: "drafts", value: [] };
		if (action === "templates") return { type: "templates", value: [] };
		if (action === "validate") return { type: "validation", value: { valid: true, diagnostics: [] } };
		if (action === "publish") throw message;
		throw new Error(`Unexpected action: ${action}`);
	});
	let state!: ReturnType<typeof useNeutralDraft>;
	render(() => {
		state = useNeutralDraft(() => "/repo");
		return <output aria-label="Editor error">{state.error()}</output>;
	});
	await waitFor(() => expect(state.busy()).toBe(false));
	state.choose({
		id: "review",
		project: "/repo",
		name: "Review",
		revision: 1,
		latest_published_revision: 0,
		definition: blankDefinition(),
		editor: { labels: {}, presets: {} },
	});
	await state.perform(state.publish);
	expect(screen.getByLabelText("Editor error").textContent).toBe(message);
	expect(state.draft()?.latest_published_revision).toBe(0);
});
