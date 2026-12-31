import catalogueExclusions from "../components/SettingsPanel/settingsCatalogueExclusions.json";
import { settingsCatalogue } from "../generated/settingsCatalogue";
import { t } from "../i18n";

export type SettingId = keyof typeof settingsCatalogue.fields;
export interface SettingDescriptor {
	id: string;
	labelKey: string;
	helpKey: string;
	label: string;
	schema: {
		[key: string]: unknown;
		description?: string;
		minimum?: number;
		maximum?: number;
		enum?: readonly unknown[];
	};
	effect: string;
	default?: unknown;
}

/** Rust owns the identity and semantics; pages retain their established presentation. */
export function settingDescriptor(id: SettingId): SettingDescriptor {
	return settingsCatalogue.fields[id];
}
/** Clamp a number to the minimum and maximum the Rust schema declares for the setting. */
export function clampToSchema(id: SettingId, value: number): number {
	const { minimum = Number.NEGATIVE_INFINITY, maximum = Number.POSITIVE_INFINITY } = settingDescriptor(id).schema;
	return Math.max(minimum, Math.min(maximum, value));
}
/** Settings whose texts are better than the generated label and description. */
const SETTING_TEXTS: Partial<Record<SettingId, { label: () => string; help: () => string }>> = {
	"app.close_behavior": {
		label: () => t("settings.catalogue.app.close_behavior.label", "When closing the main window"),
		help: () =>
			t(
				"settings.catalogue.app.close_behavior.help",
				"Ask, hide the main window, or quit. Explicit Quit still uses quit confirmation.",
			),
	},
	"app.background.tray_icon": {
		label: () => t("settings.catalogue.app.background.tray_icon.label", "Tray and menu-bar icon"),
		help: () =>
			t(
				"settings.catalogue.app.background.tray_icon.help",
				"Always, only in background, or never. Without a tray, closing minimizes the window.",
			),
	},
	"agents.hibernate_idle_minutes": {
		label: () => t("settings.catalogue.agents.hibernate_idle_minutes.label", "Hibernate idle agents after"),
		help: () =>
			t(
				"settings.catalogue.agents.hibernate_idle_minutes.help",
				"Minutes of awake idle time; zero disables automatic hibernation.",
			),
	},
	"agents.hibernate_scope": {
		label: () => t("settings.catalogue.agents.hibernate_scope.label", "Hibernate scope"),
		help: () =>
			t(
				"settings.catalogue.agents.hibernate_scope.help",
				"Only in background or always; watched and working agents remain live.",
			),
	},
	"agents.abandoned_shell_hours": {
		label: () => t("settings.catalogue.agents.abandoned_shell_hours.label", "Close abandoned shells after (hours)"),
		help: () =>
			t(
				"settings.catalogue.agents.abandoned_shell_hours.help",
				"Zero disables automatic closure. A fresh process inventory must confirm an idle shell with no children.",
			),
	},
};
export function settingLabel(id: SettingId | undefined, fallback: string): string {
	return id ? (SETTING_TEXTS[id]?.label() ?? t(settingDescriptor(id).labelKey, fallback)) : fallback;
}
export function settingHint(id: SettingId | undefined, fallback: string | undefined): string | undefined {
	return id && fallback ? (SETTING_TEXTS[id]?.help() ?? t(settingDescriptor(id).helpKey, fallback)) : fallback;
}

/** Preserve human option labels, but take the admissible values from the owner schema. */
export function settingOptions(
	id: SettingId,
	labels: Readonly<Record<string, string>> = {},
	schemaPath: readonly string[] = [],
): { value: string; label: string }[] {
	let schema: unknown = settingDescriptor(id).schema;
	for (const segment of schemaPath)
		schema = schema && typeof schema === "object" ? (schema as Record<string, unknown>)[segment] : undefined;
	const values = (schema as { enum?: readonly unknown[] } | undefined)?.enum;
	if (!values) throw new Error(`Setting ${id} does not have static choices`);
	return values.map((value) => {
		const encoded = value === null ? "" : String(value);
		return { value: encoded, label: labels[encoded] ?? (value === null ? "Default" : String(value)) };
	});
}

interface CatalogueEditorField {
	id: string;
	sensitivity: string;
	operations: readonly string[];
	schema: Record<string, unknown>;
}
/** Complex domain editors and credentials retain their existing typed owner workflows. */
export function hasCatalogueEditor(field: CatalogueEditorField): boolean {
	if (Object.hasOwn(catalogueExclusions, field.id)) return false;
	if (
		field.sensitivity === "secret" ||
		field.sensitivity === "derived_secret" ||
		!(field.operations as readonly string[]).includes("set")
	)
		return false;
	const schema = field.schema as Record<string, unknown>;
	const types = Array.isArray(schema.type) ? schema.type : [schema.type];
	return (
		types.every((type) => ["null", "string", "integer", "number", "boolean", "array"].includes(String(type))) &&
		(!types.includes("array") || (schema.items as { type?: string } | undefined)?.type === "string")
	);
}
