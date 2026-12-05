import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), error: vi.fn(), info: vi.fn(), warn: vi.fn() },
}));
vi.mock("../../../utils/updateAppConfig", () => ({ updateAppConfig: vi.fn() }));

import { saveConfigField } from "../../../components/SettingsPanel/tabs/services/servicesShared";
import { activityStore } from "../../../stores/activityStore";
import { toastsStore } from "../../../stores/toasts";
import { updateAppConfig } from "../../../utils/updateAppConfig";

afterEach(() => {
	for (const toast of [...toastsStore.toasts]) toastsStore.remove(toast.id);
	activityStore._testCancelPendingSave();
	vi.clearAllMocks();
});

describe("saveConfigField", () => {
	it("reports success when the write lands", async () => {
		vi.mocked(updateAppConfig).mockResolvedValueOnce({});
		await expect(saveConfigField(() => {})).resolves.toBe(true);
		expect(toastsStore.toasts).toHaveLength(0);
	});

	it("reports failure and raises an error toast when the write fails", async () => {
		vi.mocked(updateAppConfig).mockRejectedValueOnce(new Error("disk full"));
		await expect(saveConfigField(() => {})).resolves.toBe(false);
		expect(toastsStore.toasts.some((toast) => toast.level === "error")).toBe(true);
	});
});
