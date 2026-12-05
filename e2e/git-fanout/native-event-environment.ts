import { builtinEnvironments } from "vitest/runtime";

const dom = builtinEnvironments["happy-dom"];

export default {
	...dom,
	async setup(global, options) {
		// Undici dispatches through Node's EventTarget. Keep its native event
		// constructors so it can deliver open and message events in happy-dom.
		const { Event, MessageEvent } = global;
		const environment = await dom.setup(global, options);
		Object.defineProperties(global, {
			Event: { configurable: true, writable: true, value: Event },
			MessageEvent: { configurable: true, writable: true, value: MessageEvent },
		});
		return environment;
	},
} satisfies typeof dom;
