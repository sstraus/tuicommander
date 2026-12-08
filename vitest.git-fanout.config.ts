import solid from "vite-plugin-solid";
import { defineConfig } from "vitest/config";

const origin = process.env.TUIC_GIT_FANOUT_ORIGIN;
if (!origin || !/^http:\/\/127\.0\.0\.1:\d+$/.test(origin)) {
	throw new Error("Run the Git fan-out smoke through its private Axum fixture");
}

export default defineConfig({
	plugins: [solid()],
	resolve: { conditions: ["development", "browser"] },
	test: {
		include: ["e2e/git-fanout/branches.web.tsx"],
		environment: "./e2e/git-fanout/native-event-environment.ts",
		environmentOptions: { happyDOM: { url: origin } },
	},
});
