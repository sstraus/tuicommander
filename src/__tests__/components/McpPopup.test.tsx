import { render } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mockToggleServer = vi.fn();
const mockToggleServerForProject = vi.fn().mockResolvedValue(undefined);
const mockEffectiveEnabledForRepo = vi.fn().mockReturnValue(true);
const mockClose = vi.fn();
const mockOnOpenSettings = vi.fn();

let mockState = {
	isOpen: true,
	servers: [
		{
			id: "id-alpha",
			name: "alpha",
			transport: { type: "http", url: "http://localhost:8080/mcp" },
			enabled: true,
			timeout_secs: 30,
		},
		{
			id: "id-beta",
			name: "beta",
			transport: { type: "stdio", command: "npx", args: ["-y", "server"] },
			enabled: false,
			timeout_secs: 30,
		},
	],
	status: [
		{ name: "alpha", status: "ready", transport: { type: "http" }, tool_count: 5 },
		{ name: "beta", status: "disabled", transport: { type: "stdio" }, tool_count: 0 },
	],
	saving: false,
	projectAllowlist: null as string[] | null,
};

vi.mock("../../stores/mcpPopup", () => ({
	mcpPopupStore: {
		get state() {
			return mockState;
		},
		toggleServer: mockToggleServer,
		toggleServerForProject: mockToggleServerForProject,
		effectiveEnabledForRepo: mockEffectiveEnabledForRepo,
		close: mockClose,
		listenForStatusChanges: vi.fn().mockResolvedValue(() => {}),
		refreshStatus: vi.fn().mockResolvedValue(undefined),
	},
}));

describe("McpPopup", () => {
	let McpPopup: typeof import("../../components/McpPopup/McpPopup").McpPopup;

	beforeEach(async () => {
		vi.resetModules();
		mockToggleServer.mockReset();
		mockToggleServerForProject.mockReset().mockResolvedValue(undefined);
		mockEffectiveEnabledForRepo.mockReset().mockReturnValue(true);
		mockClose.mockReset();
		mockOnOpenSettings.mockReset();

		mockState = {
			isOpen: true,
			servers: [
				{
					id: "id-alpha",
					name: "alpha",
					transport: { type: "http", url: "http://localhost:8080/mcp" },
					enabled: true,
					timeout_secs: 30,
				},
				{
					id: "id-beta",
					name: "beta",
					transport: { type: "stdio", command: "npx", args: ["-y", "server"] },
					enabled: false,
					timeout_secs: 30,
				},
			],
			status: [
				{ name: "alpha", status: "ready", transport: { type: "http" }, tool_count: 5 },
				{ name: "beta", status: "disabled", transport: { type: "stdio" }, tool_count: 0 },
			],
			saving: false,
			projectAllowlist: null,
		};

		vi.doMock("../../stores/mcpPopup", () => ({
			mcpPopupStore: {
				get state() {
					return mockState;
				},
				toggleServer: mockToggleServer,
				toggleServerForProject: mockToggleServerForProject,
				effectiveEnabledForRepo: mockEffectiveEnabledForRepo,
				close: mockClose,
				listenForStatusChanges: vi.fn().mockResolvedValue(() => {}),
				refreshStatus: vi.fn().mockResolvedValue(undefined),
			},
		}));

		McpPopup = (await import("../../components/McpPopup/McpPopup")).McpPopup;
	});

	it("renders server rows when open", () => {
		const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);
		const names = container.querySelectorAll("[class*='name']");
		const nameTexts = Array.from(names).map((n) => n.textContent);
		expect(nameTexts).toContain("alpha");
		expect(nameTexts).toContain("beta");
	});

	it("sends 'Manage in Settings' straight to the upstream MCP block", async () => {
		const { SETTINGS_SECTION_UPSTREAM_MCP } = await import("../../components/SettingsPanel/sections");
		const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

		const link = Array.from(container.querySelectorAll("button")).find((b) => b.textContent === "Manage in Settings");
		expect(link).toBeDefined();
		(link as HTMLElement).click();

		// Without the section the tab opens at the top and the block is off-screen.
		expect(mockOnOpenSettings).toHaveBeenCalledWith("mcp", SETTINGS_SECTION_UPSTREAM_MCP);
		expect(mockClose).toHaveBeenCalled();
	});

	describe("per-project toggle", () => {
		it("renders project toggle when projectAllowlist is set (active repo)", () => {
			mockState.projectAllowlist = ["alpha"];
			mockEffectiveEnabledForRepo.mockImplementation((name: string) => name === "alpha");

			const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

			// Should have project toggle elements
			const projectToggles = container.querySelectorAll("[data-testid='project-toggle']");
			expect(projectToggles.length).toBeGreaterThan(0);
		});

		it("hides project toggle when projectAllowlist is null (no active repo)", () => {
			mockState.projectAllowlist = null;

			const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

			const projectToggles = container.querySelectorAll("[data-testid='project-toggle']");
			expect(projectToggles.length).toBe(0);
		});

		it("calls toggleServerForProject when project toggle is clicked", () => {
			mockState.projectAllowlist = ["alpha"];
			mockEffectiveEnabledForRepo.mockImplementation((name: string) => name === "alpha");

			const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

			const projectToggles = container.querySelectorAll("[data-testid='project-toggle']");
			// Click the first project toggle (alpha row)
			const alphaToggle = Array.from(projectToggles).find((el) => {
				const row = el.closest("[class*='item']");
				return row?.querySelector("[class*='name']")?.textContent === "alpha";
			});

			expect(alphaToggle).toBeDefined();
			(alphaToggle as HTMLElement).click();

			expect(mockToggleServerForProject).toHaveBeenCalledWith("alpha");
		});

		it("shows filtered indicator when server is globally enabled but project-disabled", () => {
			mockState.projectAllowlist = ["beta"]; // alpha excluded
			mockEffectiveEnabledForRepo.mockImplementation((name: string) => name !== "alpha");

			const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

			// The alpha row should have a filtered indicator
			const filteredBadges = container.querySelectorAll("[data-testid='project-filtered']");
			expect(filteredBadges.length).toBeGreaterThan(0);
		});

		it("does not show filtered indicator when all servers match global state", () => {
			// No project allowlist — everything follows global
			mockState.projectAllowlist = null;
			mockEffectiveEnabledForRepo.mockReturnValue(true);

			const { container } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);

			const filteredBadges = container.querySelectorAll("[data-testid='project-filtered']");
			expect(filteredBadges.length).toBe(0);
		});
	});

	// Catches: the popup closes before the status listener finishes registering, so the late
	// unlisten is never called and the listener leaks for the rest of the session (review #99).
	it("releases the status listener that registers after the popup already closed", async () => {
		const { mcpPopupStore } = await import("../../stores/mcpPopup");
		const unlisten = vi.fn();
		let registered!: (fn: () => void) => void;
		vi.mocked(mcpPopupStore.listenForStatusChanges).mockReturnValueOnce(
			new Promise<() => void>((resolve) => {
				registered = resolve;
			}),
		);
		const { unmount } = render(() => <McpPopup onOpenSettings={mockOnOpenSettings} />);
		unmount();

		registered(unlisten);
		await Promise.resolve();

		expect(unlisten).toHaveBeenCalledTimes(1);
	});
});
