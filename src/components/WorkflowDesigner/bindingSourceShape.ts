import { VALUE_TYPES } from "./catalogTypes";
import type { DataSource } from "./MappingFields";

/** Only edit understood shapes. Unknown imports remain visible without normalization. */
export function knownBindingSource(source: unknown): source is DataSource {
	if (!source || typeof source !== "object" || Array.isArray(source)) return false;
	const s = source as Record<string, unknown>;
	const keys: Record<string, string[]> = {
		workflow_input: ["source", "field"],
		activity_output: ["source", "activity", "field"],
		scope_output: ["source", "scope", "field"],
		constant: ["source", "value"],
		projection: ["source", "from", "pointer", "value_type"],
		object: ["source", "fields"],
	};
	const expected = typeof s.source === "string" ? keys[s.source] : undefined;
	if (!expected || Object.keys(s).length !== expected.length || !expected.every((key) => Object.hasOwn(s, key)))
		return false;
	switch (s.source) {
		case "workflow_input":
			return typeof s.field === "string";
		case "activity_output":
			return typeof s.field === "string" && Number.isSafeInteger(s.activity) && Number(s.activity) >= 0;
		case "scope_output":
			return typeof s.field === "string" && typeof s.scope === "string";
		case "constant":
			return true;
		case "projection":
			return typeof s.pointer === "string" && VALUE_TYPES.some((type) => type === s.value_type);
		case "object":
			return s.fields !== null && typeof s.fields === "object" && !Array.isArray(s.fields);
		default:
			return false;
	}
}
