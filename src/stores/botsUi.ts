import { createSignal } from "solid-js";
import type { Bot, BotInput } from "../components/Bots/types";
import { invoke } from "../invoke";
import { appLogger } from "./appLogger";
import { mdTabsStore } from "./mdTabs";
import { toastsStore } from "./toasts";

const [visible, setVisible] = createSignal(false);
const [selectedId, select] = createSignal("");
const [creating, setCreating] = createSignal(false);
const [initialType, setInitialType] = createSignal<BotInput["botType"]>("orchestrator");
export const botsUi = {
	visible,
	selectedId,
	select,
	open: () => setVisible(true),
	close: () => setVisible(false),
	creating,
	initialType,
	create: () => {
		setInitialType("orchestrator");
		setCreating(true);
	},
	async openArchitect() {
		try {
			const architect = (await invoke<Bot[]>("list_bots")).find((bot) => bot.botType === "architect");
			if (architect) {
				select(architect.id);
				mdTabsStore.addBot(architect.id, architect.name);
			} else {
				setInitialType("architect");
				setCreating(true);
			}
		} catch (error) {
			appLogger.error("app", "Cannot open Architect", error);
			toastsStore.add("Cannot open Architect", String(error), "error");
		}
	},
	closeForm: () => setCreating(false),
};
