import recorded from "./settings-concurrency/app-defaults.json";

/**
 * The `load_config` reply: the recorded real defaults (see settings-concurrency/README.md) with
 * the fields a test cares about replaced. An override key the recorded reply does not have throws,
 * so a renamed or dropped backend field fails the dependent tests instead of passing on a fake.
 * `base` is a seam for the shape-change witness only.
 */
export function recordedConfig(overrides: Record<string, unknown> = {}, base: Record<string, unknown> = recorded) {
	const unknown = Object.keys(overrides).filter((key) => !(key in base));
	if (unknown.length) throw new Error(`recorded load_config reply has no field: ${unknown.join(", ")}`);
	return { ...structuredClone(base), ...overrides };
}
