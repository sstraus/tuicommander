/** ego's `_meta` namespace (ego 1214): one flat `it.straus.ego/<name>` key per field. */
const EGO_META_PREFIX = "it.straus.ego/";

/** The `it.straus.ego/*` fields of an ACP object's `_meta`, by bare name, when it has any. */
export function egoMeta(record: object): Record<string, unknown> | undefined {
	const meta = (record as { _meta?: unknown })._meta;
	if (!meta || typeof meta !== "object") return undefined;
	let fields: Record<string, unknown> | undefined;
	for (const [key, value] of Object.entries(meta)) {
		if (!key.startsWith(EGO_META_PREFIX)) continue;
		fields ??= {};
		fields[key.slice(EGO_META_PREFIX.length)] = value;
	}
	return fields;
}
