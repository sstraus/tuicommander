import { createSignal, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { writeClipboard } from "../../utils/clipboard";
import { Button } from "../ui/Button";
import c from "./BotsDialog.module.css";
import type { BotProblem } from "./types";

/** The one notice of a bot that does not work, with what the user can do about it. */
export function BotProblemCard(props: {
	problem: BotProblem;
	disabled: boolean;
	/** Look for the program again. Resolves to `false` when the request failed. */
	onCheck: () => Promise<boolean>;
	onSettings?: () => void;
}) {
	const [checked, setChecked] = createSignal(false);
	const [copied, setCopied] = createSignal(false);
	const copy = (command: string) =>
		writeClipboard(command)
			.then(() => setCopied(true))
			.catch((error) => appLogger.error("app", "Copy failed", error));
	return (
		<section class={c.problem} role="status">
			<Show when={props.problem.missing} fallback={<p>{props.problem.text}</p>}>
				{(missing) => (
					<>
						<strong>
							{t("bots.notInstalled", "{executable} is not installed", { executable: missing().executable })}
						</strong>
						<Show
							when={missing().installCommand}
							fallback={
								<p>
									{t("bots.missingProgram", "This bot needs {executable}, which is not on this computer.", {
										executable: missing().executable,
									})}
								</p>
							}
						>
							{(command) => (
								<>
									<p>
										{t(
											"bots.installHint",
											"This bot needs {executable} to run {agent}. Run this command in a terminal, then select Try again:",
											{ executable: missing().executable, agent: missing().agent },
										)}
									</p>
									<code class={c.command}>{command()}</code>
								</>
							)}
						</Show>
						<Show when={checked()}>
							<p>{t("bots.stillMissing", "{executable} is still not found.", { executable: missing().executable })}</p>
						</Show>
					</>
				)}
			</Show>
			<div class={c.problemActions}>
				<Show when={props.problem.missing?.installCommand}>
					{(command) => (
						<Button onClick={() => void copy(command())}>
							{copied() ? t("statusBar.copied", "Copied!") : t("bots.copyCommand", "Copy command")}
						</Button>
					)}
				</Show>
				<Show when={props.problem.missing}>
					<Button
						variant="primary"
						disabled={props.disabled}
						onClick={() => {
							setChecked(false);
							void props.onCheck().then(setChecked);
						}}
					>
						{t("bots.tryAgain", "Try again")}
					</Button>
				</Show>
				<Show when={props.onSettings}>
					<Button onClick={() => props.onSettings?.()}>{t("bots.openSettings", "Bot settings")}</Button>
				</Show>
			</div>
		</section>
	);
}
