import { invoke } from "../../invoke";
import { HttpRpcError } from "../../transport";
import type { ActivityDescriptor, ActivityInstance, DescriptorId, JsonValue, ObjectSchema } from "./catalogTypes";
import type { InputBindings } from "./MappingFields";
import type { Approval, Inspection, Preview, RunView } from "./neutralInspectionTypes";
import type {
	NeutralTriggerBinding,
	TriggerAdmission,
	TriggerBindingDraft,
	TriggerEvent,
	TriggerPreview,
	TriggerSource,
} from "./triggerTypes";

/** The readable reason of a failed backend call. */
export function plainMessage(cause: unknown): string {
	return cause instanceof HttpRpcError ? cause.detail : String(cause);
}

export interface NeutralLimits {
	max_activations: number;
	max_concurrency: number;
	max_duration_ms: number;
	effect_quotas?: Record<string, number>;
}

export type ControlNode =
	| { type: "start" }
	| { type: "end"; outcome: string }
	| { type: "activity"; activity: number }
	| { type: "condition"; condition: string }
	| { type: "collection" | "fork"; scope: string }
	| { type: "loop"; scope: string; condition: string }
	| { type: "wait"; duration_ms: number };
export interface PublicationRef {
	project: string;
	id: string;
	revision: number;
}
export interface NeutralDefinition {
	control: { nodes: Record<string, ControlNode>; edges: Record<string, Record<string, string>> };
	outputs: ObjectSchema;
	outcomes: string[];
	inputs: ObjectSchema;
	subject: { required: boolean; fields: ObjectSchema } | null;
	instances: ActivityInstance[];
	input_bindings: Record<string, InputBindings>;
	conditions: Record<string, JsonValue>;
	collections: Record<string, JsonValue>;
	loops: Record<string, JsonValue>;
	forks: Record<string, JsonValue>;
	output_bindings: InputBindings;
	subflows: PublicationRef[];
}
export interface EditorMetadata {
	labels: Record<string, string>;
	presets: Record<string, string>;
}
export interface NeutralDraft {
	editor: EditorMetadata;
	id: string;
	project: string;
	name: string;
	revision: number;
	latest_published_revision: number;
	definition: NeutralDefinition;
}
export interface NeutralPublication {
	editor: EditorMetadata;
	format_version: number;
	id: string;
	project: string;
	revision: number;
	definition: NeutralDefinition;
	pins: { pins: { id: ActivityDescriptor["id"]; sha256: string }[] };
	subflow_pins: { reference: PublicationRef; sha256: string }[];
}
export interface NeutralTemplate {
	key: string;
	name: string;
	description: string;
	editor: EditorMetadata;
	definition: NeutralDefinition;
}
export interface Diagnostic {
	path: string;
	code: string;
	message: string;
}
export interface Catalog {
	activities: ActivityDescriptor[];
	latest_activities: ActivityDescriptor[];
	metanodes: NeutralPublication[];
	unreadable_metanodes: { id: string; revision: number; reason: string }[];
}
export interface ActivityPreset {
	format_version: number;
	project: string;
	id: string;
	revision: number;
	instance: ActivityInstance;
	descriptor_pin: { id: ActivityDescriptor["id"]; sha256: string };
}
export interface CorrectionRegion {
	max_corrections: number;
	criteria: { criteria: string[] };
	selected: ActivityInstance;
}
export interface CorrectionRegionView {
	region: CorrectionRegion;
	definition: NeutralDefinition;
}
export type WorkflowEdit =
	| { op: "route"; node: string; port: string; target: string }
	| { op: "input_default"; field: string; value: JsonValue }
	| { op: "model"; node: string; branch?: string; profile: string; model: string; effort: string }
	| { op: "add_instruction"; node: string; branch?: string; text: string };

export interface NeutralReplies {
	authored:
		| { saved: true; id: string; revision: number; name: string; warnings: JsonValue[] }
		| {
				saved: false;
				digest: string;
				name: string;
				changes: JsonValue[];
				validation: NeutralReplies["validation"];
				warnings: JsonValue[];
				operations: DescriptorId[];
				requirements: ({ purpose: string; capabilities: string[]; policy: string } | null)[];
				target_checked: boolean;
				control: NeutralDefinition["control"];
				forks: NeutralDefinition["forks"];
				inputs: string[];
				outcomes: string[];
		  };
	correction_region: CorrectionRegionView;
	catalog: Catalog;
	drafts: NeutralDraft[];
	draft: NeutralDraft;
	templates: NeutralTemplate[];
	validation: { valid: boolean; diagnostics: Diagnostic[] };
	publication: NeutralPublication;
	preset: ActivityPreset;
	operation: ActivityDescriptor;
	preview: Preview;
	inspection: Inspection;
	runs: RunView[];
	schema: ObjectSchema;
	trigger_bindings: NeutralTriggerBinding[];
	trigger_binding: NeutralTriggerBinding;
	trigger_preview: TriggerPreview;
	trigger_admission: TriggerAdmission[];
}
export interface ScriptRegistration {
	id: DescriptorId;
	purpose: string;
	program: string;
	source: { type: "text"; text: string } | { type: "file"; path: string };
	inputs: ObjectSchema;
	outputs: ObjectSchema;
	outcomes: string[];
	// The Designer authors the bounded, structured, read-only policy only.
	policy: {
		version: 1;
		timeout_secs: number;
		input_bytes: number;
		stdout_bytes: number;
		stderr_bytes: number;
		artifact_limit: 0;
		resources: [];
		environment_refs: Record<string, never>;
		secret_refs: Record<string, never>;
		mutation: false;
		retry: "never";
		reconciliation: { type: "read_only" };
		output: { type: "structured" };
	};
}

export type NeutralAction =
	| {
			action: "author";
			target_operations?: DescriptorId[];
			base:
				| { kind: "definition"; name: string; definition: NeutralDefinition; editor?: EditorMetadata }
				| { kind: "template"; key: string; name: string }
				| { kind: "draft"; id: string; expected_revision: number };
			edits?: WorkflowEdit[];
			save_digest?: string;
	  }
	| { action: "correction_region"; region: CorrectionRegion }
	| { action: "trigger_schema"; source: TriggerSource; kind: string }
	| { action: "trigger_bindings" }
	| { action: "save_trigger_binding"; expected_revision: number; draft: TriggerBindingDraft }
	| {
			action: "enable_trigger_binding";
			id: string;
			expected_revision: number;
			enabled: boolean;
			acknowledged_overlaps: Record<string, number>;
	  }
	| { action: "preview_trigger_mapping"; draft: TriggerBindingDraft; snapshot: TriggerEvent }
	| { action: "replay_trigger"; binding_id: string; resource: string; generation?: string; replay_id: string }
	| { action: "catalog" | "list_drafts" | "templates" }
	| { action: "get_draft"; id: string }
	| { action: "create_draft"; name: string; definition: NeutralDefinition; editor?: EditorMetadata }
	| {
			action: "update_draft";
			id: string;
			expected_revision: number;
			name: string;
			definition: NeutralDefinition;
			editor?: EditorMetadata;
	  }
	| { action: "validate"; definition: unknown }
	| {
			action: "preview";
			definition: NeutralDefinition;
			inputs: Record<string, JsonValue>;
			subject: Record<string, JsonValue> | null;
	  }
	| { action: "publish"; id: string; expected_revision: number }
	| { action: "get_publication"; id: string; revision: number }
	| { action: "clone_publication"; id: string; revision: number; name: string }
	| { action: "save_preset"; id: string; expected_revision: number; instance: ActivityInstance }
	| { action: "get_preset"; id: string; revision: number }
	| { action: "inspect"; run_id: string; after_sequence: number; limit: number }
	| { action: "list_runs" }
	| {
			action: "answer";
			run_id: string;
			command_id: string;
			expected_sequence: number;
			key: Approval["key"];
			revision: number;
			approved: boolean;
	  }
	| {
			action: "operator_answer";
			run_id: string;
			command_id: string;
			expected_sequence: number;
			key: Approval["key"];
			revision: number;
			answer: { request: JsonValue; accept: boolean; reason: string };
	  }
	| { action: "save_script"; expected_version: number; script: ScriptRegistration }
	/** The backend reads the publication and pins its digest; the caller never sends one. */
	| { action: "save_subflow"; expected_version: number; id: DescriptorId; publication: PublicationRef }
	| {
			action: "start";
			request: {
				publication: PublicationRef;
				/** A fresh id per click; the backend returns the same run for a retried id. */
				request_id: string;
				inputs: Record<string, JsonValue>;
				subject: Record<string, JsonValue> | null;
				limits: NeutralLimits;
			};
	  };
export function neutralClient(project: () => string) {
	return async <K extends keyof NeutralReplies>(action: NeutralAction, expected: K): Promise<NeutralReplies[K]> => {
		const reply = await invoke<{ type: string; value: NeutralReplies[K] }>("workflow_neutral_action", {
			project: project(),
			action,
		});
		if (reply.type !== expected) throw new Error(`Unexpected neutral workflow reply: ${reply.type}`);
		return reply.value;
	};
}
export function blankDefinition(): NeutralDefinition {
	return {
		control: {
			nodes: { start: { type: "start" }, end: { type: "end", outcome: "completed" } },
			edges: { start: { next: "end" } },
		},
		inputs: { fields: {} },
		outputs: { fields: {} },
		outcomes: ["completed"],
		subject: null,
		instances: [],
		input_bindings: {},
		conditions: {},
		collections: {},
		loops: {},
		forks: {},
		output_bindings: {},
		subflows: [],
	};
}
