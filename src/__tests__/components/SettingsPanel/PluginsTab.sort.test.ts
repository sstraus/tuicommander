import { describe, expect, it } from "vitest";
import { sortPlugins } from "../../../components/SettingsPanel/tabs/PluginsTab";
import { PluginLogger } from "../../../plugins/pluginLogger";
import type { PluginState } from "../../../stores/pluginStore";

function make(id: string, opts: Partial<PluginState> = {}): PluginState {
	return {
		id,
		manifest: { name: opts.manifest?.name ?? id, version: "1.0.0" } as PluginState["manifest"],
		enabled: true,
		loaded: true,
		paused: false,
		error: null,
		logger: new PluginLogger(),
		...opts,
	};
}

describe("sortPlugins", () => {
	it("places enabled plugins before disabled plugins", () => {
		const plugins = [make("e-disabled", { enabled: false }), make("e-enabled", { enabled: true })];
		expect(sortPlugins(plugins).map((p) => p.id)).toEqual(["e-enabled", "e-disabled"]);
	});

	it("sorts alphabetically by display name within the same bucket", () => {
		const plugins = [
			make("c", { manifest: { name: "Charlie", version: "1" } as PluginState["manifest"] }),
			make("a", { manifest: { name: "alpha", version: "1" } as PluginState["manifest"] }),
			make("b", { manifest: { name: "Bravo", version: "1" } as PluginState["manifest"] }),
		];
		expect(sortPlugins(plugins).map((p) => p.id)).toEqual(["a", "b", "c"]);
	});

	it("falls back to id when manifest.name is missing", () => {
		const plugins = [make("zebra", { manifest: null }), make("apple", { manifest: null })];
		expect(sortPlugins(plugins).map((p) => p.id)).toEqual(["apple", "zebra"]);
	});

	it("does not mutate the input array", () => {
		const plugins = [make("b", {}), make("a", {})];
		const original = [...plugins];
		sortPlugins(plugins);
		expect(plugins).toEqual(original);
	});
});
