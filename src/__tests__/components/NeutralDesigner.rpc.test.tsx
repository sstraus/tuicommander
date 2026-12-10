import { fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { NeutralDesigner } from "../../components/WorkflowDesigner/NeutralDesigner";
import {
	type NeutralAction,
	type NeutralDefinition,
	type NeutralReplies,
	neutralClient,
} from "../../components/WorkflowDesigner/neutralClient";
import { activityStore } from "../../stores/activityStore";
import authoring from "../fixtures/workflow/neutral-transport-authoring.json";
import engine from "../fixtures/workflow/neutral-transport-engine.json";

// Keep invoke(), rpc(), HTTP error decoding and the command mapper real.
// Only the network edge returns recorded engine replies; no running backend is claimed.
vi.mock("../../transport", async (original) => ({
	...(await original<typeof import("../../transport")>()),
	subscribeEvents: vi.fn(async () => () => {}),
}));
const requests: { project: string | null; method: string | undefined; action: Record<string, unknown> }[] = [];
let missingCatalog = false;
let savedScripts: Record<string, unknown>[] = [];
let scriptRefusal: { detail: string; status: number } | undefined;
let failCatalogAfterScriptSave = false;
let testRefusal: { action: string; detail: string; status: number } | undefined;
let testValidation: NeutralReplies["validation"] | undefined;
let testStatus: Record<string, unknown> = { type: "running" };
const testDraftId = "pinned-script-test";
const testRunId = "script-run-id";
const testInspection = (status: Record<string, unknown>) =>
	Response.json({
		type: "inspection",
		value: {
			snapshot: {
				run: { id: testRunId },
				status,
				outputs: status.type === "completed" ? { values: { answer: 6 } } : null,
			},
			events: [],
		},
	});

const fetchReply = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
	const url = new URL(String(input));
	if (init?.method === "GET") return Response.json([]);
	if (url.pathname !== "/workflows/neutral/action") throw new Error(`Unexpected HTTP route: ${url.pathname}`);
	const action = JSON.parse(String(init?.body)) as Record<string, unknown>;
	requests.push({ project: url.searchParams.get("path"), method: init?.method, action });
	if (missingCatalog && action.action === "catalog")
		return Response.json({ error: "native catalog not installed" }, { status: 400 });
	if (url.searchParams.get("path") === engine.project && action.action === "inspect")
		return Response.json(engine.inspection);
	expect(url.searchParams.get("path")).toBe(authoring.project);
	if (testRefusal && action.action === testRefusal.action)
		return Response.json({ error: testRefusal.detail }, { status: testRefusal.status });
	switch (action.action) {
		case "create_draft":
			return Response.json({ type: "draft", value: { id: testDraftId, project: authoring.project, revision: 1 } });
		case "publish":
			return Response.json({
				type: "publication",
				value: { project: authoring.project, id: testDraftId, revision: 1 },
			});
		case "start":
			return testInspection({ type: "running" });
		case "inspect":
			return testInspection(testStatus);
		case "list_runs":
			return Response.json({ type: "runs", value: [] });
		case "catalog":
			return Response.json({
				...authoring.catalog,
				value: { ...authoring.catalog.value, activities: [...authoring.catalog.value.activities, ...savedScripts] },
			});
		case "save_script": {
			if (scriptRefusal) return Response.json({ error: scriptRefusal.detail }, { status: scriptRefusal.status });
			const script = action.script as Record<string, unknown>;
			const source = script.source as { type: string; text?: string };
			const operation = {
				id: script.id,
				purpose: script.purpose,
				handler: { name: "host.script", version: 1 },
				target: {
					type: "script",
					invocation: { type: "shell", version: 1, program: script.program, script: source.text ?? "read from file" },
				},
				config: { fields: { script: { value_type: "object", required: false, default: script.policy } } },
				inputs: script.inputs,
				subject: null,
				outputs: script.outputs,
				outcomes: script.outcomes,
				required_capabilities: [],
				execution_policies: ["local"],
			};
			savedScripts.push(operation);
			if (failCatalogAfterScriptSave) missingCatalog = true;
			return Response.json({ type: "operation", value: operation });
		}
		case "list_drafts":
			return Response.json({ type: "drafts", value: [authoring.draft.value] });
		case "get_publication":
			return Response.json(authoring.publication);
		case "clone_publication":
			return Response.json(authoring.clone);
		case "update_draft":
			return Response.json(authoring.updated_draft);
		case "preview":
			return Response.json(authoring.preview);
		case "validate":
			return Response.json(
				(action.definition as NeutralDefinition | undefined)?.instances?.[0]?.descriptor.namespace === "user"
					? { type: "validation", value: testValidation ?? { valid: true, diagnostics: [] } }
					: authoring.validation,
			);
		default:
			throw new Error(`No recorded HTTP reply for ${action.action}`);
	}
});
beforeAll(async () => {
	vi.stubGlobal("__TAURI_SHIM__", true);
	vi.stubGlobal("fetch", fetchReply);
	await activityStore.hydrate();
});
afterAll(() => vi.unstubAllGlobals());
beforeEach(() => {
	requests.length = 0;
	fetchReply.mockClear();
	missingCatalog = false;
	savedScripts = [];
	scriptRefusal = undefined;
	failCatalogAfterScriptSave = false;
	testRefusal = undefined;
	testValidation = undefined;
	testStatus = { type: "running" };
});

it("keeps independent drafts visible when the real RPC path returns missing native catalog and recovers on refresh", async () => {
	missingCatalog = true;
	render(() => <NeutralDesigner project={authoring.project} />);
	expect(await screen.findByRole("alert")).toHaveTextContent("native catalog not installed");
	fireEvent.click(screen.getByRole("button", { name: "Drafts" }));
	expect(screen.getByRole("button", { name: "operation · revision 1" })).toBeInTheDocument();
	expect(screen.queryByRole("button", { name: "Add increment · v1" })).not.toBeInTheDocument();
	await waitFor(() => expect(screen.getByRole("button", { name: "Save draft" })).not.toBeDisabled());
	fireEvent.click(screen.getByRole("button", { name: "operation · revision 1" }));
	expect(screen.getByLabelText("Workflow name")).toHaveValue("operation");
	expect(screen.getByRole("alert")).toHaveTextContent("native catalog not installed");
	missingCatalog = false;
	await waitFor(() => expect(screen.getByRole("button", { name: "Refresh catalog" })).not.toBeDisabled());
	fireEvent.click(screen.getByRole("button", { name: "Refresh catalog" }));
	await screen.findByRole("button", { name: "Add increment · v1" });
	expect(screen.queryByRole("alert")).not.toBeInTheDocument();
	expect(requests.every((request) => request.method === "POST" && request.project === authoring.project)).toBe(true);
});

it("sends exact neutral definitions and pins through invoke and HTTP without fixture-only client routing", async () => {
	const call = neutralClient(() => authoring.project);
	const definition = authoring.draft.value.definition as NeutralDefinition;
	const pin = authoring.publication.value;
	const cases: { action: NeutralAction; expected: keyof NeutralReplies; value: unknown }[] = [
		{ action: { action: "catalog" }, expected: "catalog", value: authoring.catalog.value },
		{ action: { action: "get_publication", id: pin.id, revision: pin.revision }, expected: "publication", value: pin },
		{
			action: { action: "clone_publication", id: pin.id, revision: pin.revision, name: "copy" },
			expected: "draft",
			value: authoring.clone.value,
		},
		{
			action: {
				action: "update_draft",
				id: authoring.draft.value.id,
				expected_revision: 1,
				name: "operation",
				definition,
				editor: authoring.updated_draft.value.editor,
			},
			expected: "draft",
			value: authoring.updated_draft.value,
		},
		{
			action: {
				action: "validate",
				definition: { ...definition, input_bindings: { "0": { value: { source: "constant", value: "wrong" } } } },
			},
			expected: "validation",
			value: authoring.validation.value,
		},
		{
			action: { action: "preview", definition, inputs: { value: 7 }, subject: null },
			expected: "preview",
			value: authoring.preview.value,
		},
	];
	for (const item of cases) {
		expect(await call(item.action, item.expected)).toEqual(item.value);
		expect(requests.at(-1)).toEqual({ project: authoring.project, method: "POST", action: item.action });
	}
	expect(requests).toHaveLength(cases.length);
	expect(
		requests.some(({ action }) =>
			["publish", "start", "enable_trigger_binding", "replay_trigger"].includes(String(action.action)),
		),
	).toBe(false);
});

it("reads retained ledger envelopes through real HTTP mapping without changing their coherent project identity", async () => {
	const call = neutralClient(() => engine.project);
	const action = {
		action: "inspect" as const,
		run_id: engine.inspection.value.snapshot.run.id,
		after_sequence: 0,
		limit: 500,
	};
	expect(await call(action, "inspection")).toEqual(engine.inspection.value);
	expect(requests).toEqual([{ project: engine.project, method: "POST", action }]);
});

async function openScriptRegistration() {
	const button = await screen.findByRole("button", { name: "Register script" });
	await waitFor(() => expect(button).not.toBeDisabled());
	fireEvent.click(button);
}

function enter(label: string, value: string) {
	fireEvent.input(screen.getByLabelText(label, { exact: true }), { target: { value } });
}

it("registers pasted source and a typed contract over the real RPC path, then adds the refreshed catalog activity", async () => {
	render(() => <NeutralDesigner project={authoring.project} />);
	enter("Workflow name", "Unsaved draft title");
	await openScriptRegistration();
	enter("Script name", "transform");
	enter("Purpose", "Transform text");
	const text = "  # λ\n\nprintf '  '  \n";
	enter("Script source", text);
	enter("Script inputs new field name", "text");
	fireEvent.click(screen.getByRole("button", { name: "Add script inputs field" }));
	enter("Script outputs new field name", "answer");
	fireEvent.change(screen.getByLabelText("Script outputs new field type"), { target: { value: "integer" } });
	fireEvent.click(screen.getByRole("button", { name: "Add script outputs field" }));
	fireEvent.change(screen.getByLabelText("Script outputs answer presence"), { target: { value: "optional" } });
	enter("Outcomes", "done, skipped");
	const first = requests.length;
	fireEvent.click(screen.getByRole("button", { name: "Save script activity" }));
	const add = await screen.findByRole("button", { name: "Add transform · v1" });
	expect(requests[first]).toEqual({
		project: authoring.project,
		method: "POST",
		action: {
			action: "save_script",
			expected_version: 0,
			script: {
				id: { namespace: "user", name: "transform", version: 1 },
				purpose: "Transform text",
				program: "sh",
				source: { type: "text", text },
				inputs: { fields: { text: { value_type: "string", required: true, default: null } } },
				outputs: { fields: { answer: { value_type: "integer", required: false, default: null } } },
				outcomes: ["done", "skipped"],
				policy: {
					version: 1,
					timeout_secs: 5,
					input_bytes: 4096,
					stdout_bytes: 4096,
					stderr_bytes: 4096,
					artifact_limit: 0,
					resources: [],
					environment_refs: {},
					secret_refs: {},
					mutation: false,
					retry: "never",
					reconciliation: { type: "read_only" },
					output: { type: "structured" },
				},
			},
		},
	});
	expect(requests.slice(first + 1).map(({ action }) => action.action)).toContain("catalog");
	expect(screen.getByLabelText("Workflow name")).toHaveValue("Unsaved draft title");
	await waitFor(() => expect(add).not.toBeDisabled());
	fireEvent.click(add);
	expect(screen.getByRole("region", { name: "Catalog activity inspector" })).toBeInTheDocument();
	expect(screen.getByLabelText("Execution policy")).toHaveValue("local");
	expect(
		requests
			.slice(first)
			.every(({ action }) => ["save_script", "catalog", "list_drafts", "templates"].includes(String(action.action))),
	).toBe(true);
});

it("keeps project file edits after a refusal and reloads before saving a concurrent successor", async () => {
	render(() => <NeutralDesigner project={authoring.project} />);
	await openScriptRegistration();
	enter("Script name", "from-file");
	enter("Purpose", "Transform from a project file");
	enter("Interpreter", "python3");
	enter("Script source", "this inactive draft must not travel");
	fireEvent.change(screen.getByLabelText("Source type"), { target: { value: "file" } });
	enter("Project-relative path", "scripts/missing.py");
	const save = screen.getByRole("button", { name: "Save script activity" });
	scriptRefusal = { detail: 'invalid script authoring: source.path "scripts/missing.py": file not found', status: 400 };
	fireEvent.click(save);
	expect(await screen.findByRole("alert")).toHaveTextContent(scriptRefusal.detail);
	expect(screen.getByLabelText("Project-relative path")).toHaveValue("scripts/missing.py");
	enter("Project-relative path", "scripts/transform.py");
	scriptRefusal = { detail: "conflict: stale reusable operation version", status: 409 };
	fireEvent.click(save);
	await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("stale reusable operation version"));
	expect(save).toBeDisabled();
	// A different author wrote v1 while the form was open.
	savedScripts.push({
		...authoring.catalog.value.activities[0],
		id: { namespace: "user", name: "from-file", version: 1 },
		target: { type: "script", invocation: {} },
	});
	fireEvent.click(screen.getByRole("button", { name: "Reload catalog" }));
	await waitFor(() => expect(save).not.toBeDisabled());
	expect(screen.getByText(/Save version 2/)).toBeInTheDocument();
	scriptRefusal = undefined;
	fireEvent.click(save);
	await screen.findByRole("button", { name: "Add from-file · v2" });
	const saves = requests.filter(({ action }) => action.action === "save_script").map(({ action }) => action);
	expect(saves).toHaveLength(3);
	expect(saves[2]).toMatchObject({
		expected_version: 1,
		script: { id: { namespace: "user", name: "from-file", version: 2 }, program: "python3" },
	});
	expect((saves[2].script as Record<string, unknown>).source).toEqual({ type: "file", path: "scripts/transform.py" });
});

it("distinguishes a saved script from a failed catalog reload without submitting again", async () => {
	render(() => <NeutralDesigner project={authoring.project} />);
	await openScriptRegistration();
	enter("Script name", "reload-me");
	enter("Purpose", "Register once");
	enter("Script source", "# not executed");
	failCatalogAfterScriptSave = true;
	fireEvent.click(screen.getByRole("button", { name: "Save script activity" }));
	expect(await screen.findByText(/Saved reload-me · v1/)).toHaveTextContent("after refreshing the catalog");
	expect(screen.getByRole("alert")).toHaveTextContent("native catalog not installed");
	expect(screen.getByRole("button", { name: "Test saved script" })).toBeInTheDocument();
	expect(screen.queryByRole("button", { name: "Save script activity" })).not.toBeInTheDocument();
	missingCatalog = false;
	fireEvent.click(screen.getByRole("button", { name: "Refresh catalog" }));
	await screen.findByRole("button", { name: "Add reload-me · v1" });
	expect(requests.filter(({ action }) => action.action === "save_script")).toHaveLength(1);
});

function catalogScript(version: number, value_type = "string") {
	return {
		id: { namespace: "user", name: "transform", version },
		purpose: "Transform text",
		handler: { name: "host.script", version: 1 },
		target: { type: "script", invocation: {} },
		config: { fields: {} },
		subject: null,
		inputs: { fields: { text: { value_type, required: true, default: null } } },
		outputs: { fields: { answer: { value_type: "integer", required: true, default: null } } },
		outcomes: ["done", "skipped"],
		required_capabilities: [],
		execution_policies: ["local"],
	};
}

async function openScriptTest(inputType = "string") {
	savedScripts = [catalogScript(1, inputType), catalogScript(2)];
	render(() => <NeutralDesigner project={authoring.project} />);
	const button = await screen.findByRole("button", { name: "Test script transform · v1" });
	await waitFor(() => expect(button).not.toBeDisabled());
	fireEvent.click(button);
	return within(screen.getByRole("region", { name: "Test script" }));
}

it("opens without starting, then runs exactly the selected script version and reports inspected outputs", async () => {
	const test = await openScriptTest();
	const begin = requests.length;
	expect(test.getByText(/real execution/i)).toHaveTextContent(authoring.project);
	fireEvent.input(test.getByRole("textbox", { name: "text" }), { target: { value: "normal" } });
	expect(requests).toHaveLength(begin);
	expect(requests.some(({ action }) => action.action === "start")).toBe(false);
	expect(test.queryByText(/passed/i)).not.toBeInTheDocument();
	fireEvent.click(test.getByRole("button", { name: "Run script test" }));
	expect(await test.findByText(/pending/i)).toBeInTheDocument();
	expect(test.queryByText(/passed/i)).not.toBeInTheDocument();
	expect(requests.slice(begin, begin + 4).map(({ action }) => action.action)).toEqual([
		"validate",
		"create_draft",
		"publish",
		"start",
	]);
	const { definition } = requests[begin + 1].action;
	expect(requests[begin].action.definition).toEqual(definition);
	expect(definition).toMatchObject({
		control: {
			nodes: {
				start: { type: "start" },
				work: { type: "activity", activity: 0 },
				"end-0": { type: "end", outcome: "done" },
				"end-1": { type: "end", outcome: "skipped" },
			},
			edges: { start: { next: "work" }, work: { done: "end-0", skipped: "end-1" } },
		},
		instances: [{ descriptor: catalogScript(1).id, config: {}, execution_policy: "local" }],
		inputs: catalogScript(1).inputs,
		outputs: catalogScript(1).outputs,
		input_bindings: { "0": { text: { source: "workflow_input", field: "text" } } },
		output_bindings: { answer: { source: "activity_output", activity: 0, field: "answer" } },
		outcomes: ["done", "skipped"],
	});
	expect(requests[begin + 2].action).toEqual({ action: "publish", id: testDraftId, expected_revision: 1 });
	expect(requests[begin + 3].action).toEqual({
		action: "start",
		request: {
			publication: { project: authoring.project, id: testDraftId, revision: 1 },
			request_id: expect.any(String),
			inputs: { text: "normal" },
			subject: null,
			limits: { max_activations: 4, max_concurrency: 1, max_duration_ms: 30_000 },
		},
	});
	testStatus = { type: "completed", outcome: "skipped" };
	expect(await test.findByText(/passed · outcome: skipped/i)).toBeInTheDocument();
	expect(test.getByText("Return answer")).toBeInTheDocument();
	expect(test.getByText("6")).toBeInTheDocument();
	expect(requests.slice(begin).every(({ project, method }) => project === authoring.project && method === "POST")).toBe(
		true,
	);
	expect(requests.find(({ action }) => action.action === "inspect")?.action).toEqual({
		action: "inspect",
		run_id: testRunId,
		after_sequence: 0,
		limit: 1,
	});
	expect(requests.filter(({ action }) => action.action === "start")).toHaveLength(1);
});

it("shows a terminal script diagnostic rather than passing a start response or retrying", async () => {
	const test = await openScriptTest();
	fireEvent.input(test.getByRole("textbox", { name: "text" }), { target: { value: "invalid" } });
	testStatus = { type: "failed", diagnostic: "script protocol: expected version 1" };
	fireEvent.click(test.getByRole("button", { name: "Run script test" }));
	const message = await test.findByRole("alert");
	expect(message).toHaveTextContent("Script test failed");
	expect(message).toHaveTextContent("script protocol: expected version 1");
	expect(test.queryByText(/passed/i)).not.toBeInTheDocument();
	expect(requests.filter(({ action }) => action.action === "start")).toHaveLength(1);
});

it("does not start on missing sample inputs or a validation diagnostic and preserves the input on a start refusal", async () => {
	const test = await openScriptTest();
	const begin = requests.length;
	const start = test.getByRole("button", { name: "Run script test" });
	fireEvent.click(start);
	expect(test.getByRole("alert")).toHaveTextContent("Enter a sample value for text");
	expect(requests).toHaveLength(begin);
	const text = test.getByRole("textbox", { name: "text" });
	fireEvent.input(text, { target: { value: "example" } });
	testValidation = {
		valid: false,
		diagnostics: [{ path: "instances.0", code: "missing", message: "Pinned contract unavailable" }],
	};
	fireEvent.click(start);
	await waitFor(() => expect(test.getByRole("alert")).toHaveTextContent("instances.0: Pinned contract unavailable"));
	expect(requests.slice(begin).map(({ action }) => action.action)).toEqual(["validate"]);
	testValidation = undefined;
	testRefusal = { action: "start", detail: "operator authority required", status: 403 };
	fireEvent.click(start);
	await waitFor(() => expect(test.getByRole("alert")).toHaveTextContent("operator authority required"));
	expect(text).toHaveValue("example");
	expect(test.queryByText(/passed/i)).not.toBeInTheDocument();
	expect(requests.filter(({ action }) => action.action === "inspect")).toHaveLength(0);
});

it("keeps an unavailable inspection distinct from script failure and recovers without starting again", async () => {
	const test = await openScriptTest();
	fireEvent.input(test.getByRole("textbox", { name: "text" }), { target: { value: "normal" } });
	testRefusal = { action: "inspect", detail: "inspection unavailable", status: 503 };
	fireEvent.click(test.getByRole("button", { name: "Run script test" }));
	expect(await test.findByRole("alert")).toHaveTextContent("Result not verified: inspection unavailable");
	expect(test.queryByText(/passed/i)).not.toBeInTheDocument();
	testRefusal = undefined;
	testStatus = { type: "completed", outcome: "done" };
	fireEvent.click(test.getByRole("button", { name: "Refresh test result" }));
	expect(await test.findByText(/passed · outcome: done/i)).toBeInTheDocument();
	expect(requests.filter(({ action }) => action.action === "start")).toHaveLength(1);
});

it("blocks execution when a malformed sample edit replaces a previously valid value", async () => {
	const test = await openScriptTest("object");
	const text = test.getByRole("textbox", { name: "text" });
	fireEvent.input(text, { target: { value: '{"count": 1}' } });
	const begin = requests.length;
	fireEvent.input(text, { target: { value: '{"count":' } });
	fireEvent.click(test.getByRole("button", { name: "Run script test" }));
	expect(test.getByText(/enter valid JSON for object/)).toBeInTheDocument();
	expect(requests).toHaveLength(begin);
});
