import { AGENTS, type AgentType } from "../../agents";
import { ensureAgentConfigsForRepo } from "../../stores/agentConfigs";
import { launchCommandWithPrompt, newTerminalShellFamily } from "../../utils/agentLaunchCommand";

/** Seed for launching an agent in a freshly created worktree terminal.
 *  `initCommand` is the full shell command sent on first idle (agent launch +
 *  the prompt as an argument); `launchCommand` is the bare launch command kept
 *  for resume. `deferredPrompt` is set when the terminal's shell (cmd/PowerShell)
 *  cannot carry the prompt as an argument, or the prompt is too long for one: the
 *  caller types it into the agent once it is running. */
export type AgentSeed = { agentType: AgentType; initCommand: string; launchCommand: string; deferredPrompt?: string };

/** Resolve the default agent (Claude) and its launch command, honoring the
 *  default run config of the machine that holds `repoPath`. The worktree is
 *  created on that machine, so its agent binary is the one that has to run. */
export async function resolveAutofixAgent(repoPath?: string | null): Promise<{
	agentType: AgentType;
	launchCommand: string;
}> {
	const agentType: AgentType = "claude";
	const configs = await ensureAgentConfigsForRepo(repoPath);
	const cfg = configs.getDefaultConfig(agentType);
	const launchCommand = cfg ? [cfg.command, ...cfg.args].join(" ") : AGENTS[agentType].binary;
	return { agentType, launchCommand };
}

/** Build an agent seed that launches the default agent seeded with `prompt`.
 *  For a POSIX shell the prompt is single-quoted so the shell forwards it
 *  verbatim, after `--` so that a resume can tell it from the options. cmd and
 *  PowerShell have no quoting that is safe and carries a newline, so there the
 *  prompt is deferred and typed into the agent instead of ever reaching the
 *  shell. Terminal.tsx sends `initCommand` on first shell
 *  idle via sendCommand. Shared by the auto-fix and conflict-assist flows. */
export async function buildAgentSeed(prompt: string, repoPath?: string | null): Promise<AgentSeed> {
	const { agentType, launchCommand } = await resolveAutofixAgent(repoPath);
	const initCommand = launchCommandWithPrompt(agentType, launchCommand, prompt, newTerminalShellFamily());
	if (initCommand === null) return { agentType, initCommand: launchCommand, launchCommand, deferredPrompt: prompt };
	return { agentType, initCommand, launchCommand };
}
