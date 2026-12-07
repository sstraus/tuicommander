import { fireEvent, render } from "@solidjs/testing-library";
import { describe, expect, it, vi } from "vitest";
import {
	type CleanupStep,
	PostMergeCleanupDialog,
} from "../../components/PostMergeCleanupDialog/PostMergeCleanupDialog";

const defaultProps = () => ({
	branchName: "feature/login",
	baseBranch: "main",
	repoPath: "/repo",
	isOnBaseBranch: false,
	isDefaultBranch: false,
	hasTerminals: false,
	onExecute: vi.fn(),
	onSkip: vi.fn(),
});

describe("PostMergeCleanupDialog", () => {
	it("renders all 4 cleanup steps with checkboxes", () => {
		const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} />);
		const checkboxes = container.querySelectorAll("input[type='checkbox']");
		expect(checkboxes.length).toBe(4);

		const labels = container.querySelectorAll("[data-testid^='step-label-']");
		expect(labels.length).toBe(4);
	});

	// Catches review #167: the delete-remote option offered for a fork PR.
	it("offers no remote branch deletion for a fork pull request", () => {
		const props = { ...defaultProps(), isCrossRepository: true };
		const { container } = render(() => <PostMergeCleanupDialog {...props} />);
		expect(container.querySelector("[data-testid='step-check-delete-remote']")).toBeNull();
		fireEvent.click(container.querySelector("[data-testid='execute-btn']")!);
		const steps: CleanupStep[] = props.onExecute.mock.calls[0][0];
		expect(steps.map((s) => s.id)).not.toContain("delete-remote");
	});

	it("toggling a checkbox updates its checked state", () => {
		const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} />);
		const checkbox = container.querySelector("input[data-testid='step-check-switch']") as HTMLInputElement;
		expect(checkbox.checked).toBe(true);

		fireEvent.click(checkbox);
		expect(checkbox.checked).toBe(false);

		fireEvent.click(checkbox);
		expect(checkbox.checked).toBe(true);
	});

	it("Execute button calls onExecute with checked step IDs", () => {
		const props = defaultProps();
		const { container } = render(() => <PostMergeCleanupDialog {...props} />);

		// Uncheck "pull"
		const pullCheck = container.querySelector("input[data-testid='step-check-pull']") as HTMLInputElement;
		fireEvent.click(pullCheck);

		const executeBtn = container.querySelector("[data-testid='execute-btn']")!;
		fireEvent.click(executeBtn);

		expect(props.onExecute).toHaveBeenCalledOnce();
		const steps: CleanupStep[] = props.onExecute.mock.calls[0][0];
		const checkedIds = steps.filter((s) => s.checked).map((s) => s.id);
		expect(checkedIds).toEqual(["switch", "delete-local", "delete-remote"]);
	});

	it("Skip button calls onSkip", () => {
		const props = defaultProps();
		const { container } = render(() => <PostMergeCleanupDialog {...props} />);
		const skipBtn = container.querySelector("[data-testid='skip-btn']")!;
		fireEvent.click(skipBtn);
		expect(props.onSkip).toHaveBeenCalledOnce();
	});

	it("disables checkboxes and buttons during execution", () => {
		const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} executing={true} />);
		const checkboxes = container.querySelectorAll("input[type='checkbox']");
		checkboxes.forEach((cb) => {
			expect((cb as HTMLInputElement).disabled).toBe(true);
		});
		const executeBtn = container.querySelector("[data-testid='execute-btn']") as HTMLButtonElement;
		const skipBtn = container.querySelector("[data-testid='skip-btn']") as HTMLButtonElement;
		expect(executeBtn.disabled).toBe(true);
		expect(skipBtn.disabled).toBe(true);
	});

	// Catches: Escape or an overlay click dismissing the dialog while cleanup steps still run (review #166).
	it("ignores Escape and overlay clicks while steps execute", () => {
		const props = defaultProps();
		const { container } = render(() => <PostMergeCleanupDialog {...props} executing={true} />);
		fireEvent.keyDown(document, { key: "Escape" });
		fireEvent.click(container.firstElementChild as HTMLElement);
		expect(props.onSkip).not.toHaveBeenCalled();
	});

	it("dismisses on Escape and overlay click when idle", () => {
		const props = defaultProps();
		const { container } = render(() => <PostMergeCleanupDialog {...props} />);
		fireEvent.keyDown(document, { key: "Escape" });
		fireEvent.click(container.firstElementChild as HTMLElement);
		expect(props.onSkip).toHaveBeenCalledTimes(2);
	});

	it("shows per-step status icons", () => {
		const stepStatuses = {
			switch: "success" as const,
			pull: "running" as const,
			"delete-local": "pending" as const,
			"delete-remote": "error" as const,
		};
		const { container } = render(() => (
			<PostMergeCleanupDialog {...defaultProps()} executing={true} stepStatuses={stepStatuses} />
		));
		expect(container.querySelector("[data-testid='step-status-switch']")!.textContent).toContain("\u2713"); // checkmark
		expect(container.querySelector("[data-testid='step-status-pull']")!.textContent).toContain("\u25CF"); // spinner dot
		expect(container.querySelector("[data-testid='step-status-delete-remote']")!.textContent).toContain("\u2717"); // cross
	});

	it("displays error messages per step", () => {
		const stepStatuses = { "delete-remote": "error" as const };
		const stepErrors = { "delete-remote": "remote ref does not exist" };
		const { container } = render(() => (
			<PostMergeCleanupDialog
				{...defaultProps()}
				executing={true}
				stepStatuses={stepStatuses}
				stepErrors={stepErrors}
			/>
		));
		const errorEl = container.querySelector("[data-testid='step-error-delete-remote']");
		expect(errorEl).not.toBeNull();
		expect(errorEl!.textContent).toBe("remote ref does not exist");
	});

	it("pre-unchecks 'switch' and 'pull' when already on base branch", () => {
		const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} isOnBaseBranch={true} />);
		const switchCheck = container.querySelector("input[data-testid='step-check-switch']") as HTMLInputElement;
		const pullCheck = container.querySelector("input[data-testid='step-check-pull']") as HTMLInputElement;
		expect(switchCheck.checked).toBe(false);
		// pull should also be unchecked — already on base, no need to pull after switch
		expect(pullCheck.checked).toBe(false);
	});

	it("disables 'delete-local' when branch is the default branch", () => {
		const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} isDefaultBranch={true} />);
		const deleteLocalCheck = container.querySelector(
			"input[data-testid='step-check-delete-local']",
		) as HTMLInputElement;
		expect(deleteLocalCheck.disabled).toBe(true);
		expect(deleteLocalCheck.checked).toBe(false);
	});

	describe("worktree mode", () => {
		it("renders worktree step as first step when worktreeAction is set", () => {
			const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} worktreeAction="archive" />);
			const labels = container.querySelectorAll("[data-testid^='step-label-']");
			expect(labels.length).toBe(5);
			expect(labels[0].textContent).toContain("Archive worktree");
		});

		it("worktree step shows 'Delete worktree' when worktreeAction is delete", () => {
			const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} worktreeAction="delete" />);
			const label = container.querySelector("[data-testid='step-label-worktree']");
			expect(label).not.toBeNull();
			expect(label!.textContent).toContain("Delete worktree");
		});

		it("worktree step is checked by default and included in onExecute", () => {
			const props = defaultProps();
			const { container } = render(() => <PostMergeCleanupDialog {...props} worktreeAction="archive" />);
			const wtCheck = container.querySelector("input[data-testid='step-check-worktree']") as HTMLInputElement;
			expect(wtCheck.checked).toBe(true);

			const executeBtn = container.querySelector("[data-testid='execute-btn']")!;
			fireEvent.click(executeBtn);

			const steps: CleanupStep[] = props.onExecute.mock.calls[0][0];
			const worktreeStep = steps.find((s) => s.id === "worktree");
			expect(worktreeStep).toBeDefined();
			expect(worktreeStep!.checked).toBe(true);
		});

		it("worktree mode pre-unchecks switch/pull (user is not in worktree dir)", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog {...defaultProps()} worktreeAction="archive" isOnBaseBranch={false} />
			));
			// In worktree mode, the user is working in the main repo checkout,
			// not in the worktree — switch/pull are for the main repo and should be offered
			const switchCheck = container.querySelector("input[data-testid='step-check-switch']") as HTMLInputElement;
			// switch should be available (not disabled) since the user may not be on base
			expect(switchCheck.disabled).toBe(false);
		});

		it("does not render worktree step without worktreeAction prop", () => {
			const { container } = render(() => <PostMergeCleanupDialog {...defaultProps()} />);
			const wtCheck = container.querySelector("input[data-testid='step-check-worktree']");
			expect(wtCheck).toBeNull();
		});
	});

	// This dialog IS the confirmation for the destructive worktree step — the
	// hook that runs it passes `force: true`, so the backend guard never asks
	// again. If the warning does not show here, nothing warns at all.
	describe("uncommitted work in the worktree", () => {
		it("shows backend hazards before a checked cleanup step executes", () => {
			const props = defaultProps();
			const { container } = render(() => (
				<PostMergeCleanupDialog
					{...props}
					worktreeAction="delete"
					removalWarnings={[
						"This branch has nothing of its own, not merged work",
						"Live session: Codex: gate work",
						"4 uncommitted files, including 2 untracked files",
					]}
				/>
			));
			const warning = container.querySelector("[data-testid='worktree-removal-warnings']");
			expect(warning?.textContent).toContain("nothing of its own");
			expect(warning?.textContent).toContain("Codex: gate work");
			expect(warning?.textContent).toContain("2 untracked files");
			fireEvent.click(container.querySelector("[data-testid='execute-btn']")!);
			expect(props.onExecute).toHaveBeenCalledOnce();
			expect((props.onExecute.mock.calls[0][0] as CleanupStep[]).some((step) => step.id === "worktree")).toBe(true);
			fireEvent.click(container.querySelector("input[data-testid='step-check-worktree']")!);
			expect(container.querySelector("[data-testid='worktree-removal-warnings']")).toBeNull();
		});
		const warning = (container: Element) => container.querySelector("[data-testid='worktree-dirty-warning']");

		it("warns that deleting the worktree loses the work", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog {...defaultProps()} worktreeAction="delete" worktreeDirty={true} />
			));
			expect(warning(container)!.textContent).toBe(
				"The feature/login worktree has uncommitted changes. Deleting it removes the directory — that work is lost.",
			);
		});

		it("says archiving keeps the work instead", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog {...defaultProps()} worktreeAction="archive" worktreeDirty={true} />
			));
			expect(warning(container)!.textContent).toBe(
				"The feature/login worktree has uncommitted changes. They move to __archived/ with it.",
			);
		});

		it("stays silent when the worktree is clean", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog {...defaultProps()} worktreeAction="delete" worktreeDirty={false} />
			));
			expect(warning(container)).toBeNull();
		});

		it("disappears once the user unchecks the step", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog {...defaultProps()} worktreeAction="delete" worktreeDirty={true} />
			));
			expect(warning(container)).not.toBeNull();
			fireEvent.click(container.querySelector("input[data-testid='step-check-worktree']")!);
			// Nothing gets destroyed, so there is nothing to warn about.
			expect(warning(container)).toBeNull();
		});

		it("is separate from the base-repo stash warning", () => {
			const { container } = render(() => (
				<PostMergeCleanupDialog
					{...defaultProps()}
					worktreeAction="archive"
					worktreeDirty={true}
					hasDirtyFiles={true}
				/>
			));
			// Two different directories, two different warnings.
			expect(warning(container)).not.toBeNull();
			expect(container.querySelector("[data-testid='dirty-warning']")).not.toBeNull();
		});
	});
});
