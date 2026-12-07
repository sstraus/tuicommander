import { fireEvent, render } from "@solidjs/testing-library";
import { describe, expect, it, vi } from "vitest";

const { setPark } = vi.hoisted(() => ({ setPark: vi.fn() }));
vi.mock("../../stores/repositories", () => ({
	repositoriesStore: {
		getParkedRepos: () => [
			{ path: "/repos/alpha", displayName: "alpha" },
			{ path: "/repos/beta", displayName: "beta" },
		],
		setPark,
	},
}));

import { ParkedReposPopover } from "../../components/Sidebar/ParkedReposPopover";

describe("ParkedReposPopover remove button", () => {
	it("removes the repository of its own row without unparking or switching to it", () => {
		const onRemove = vi.fn();
		const onUnpark = vi.fn();
		const view = render(() => <ParkedReposPopover onClose={vi.fn()} onUnpark={onUnpark} onRemove={onRemove} />);

		fireEvent.click(view.getByRole("button", { name: "Remove beta" }));

		expect(onRemove).toHaveBeenCalledExactlyOnceWith("/repos/beta");
		expect(onUnpark).not.toHaveBeenCalled();
		expect(setPark).not.toHaveBeenCalled();
	});
});
