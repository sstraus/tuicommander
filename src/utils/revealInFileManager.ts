import { appLogger } from "../stores/appLogger";

/** Select `absPath` in the OS file manager (Finder, Explorer, the Linux file
 *  manager). Works for any path, inside a repository or not: the opener plugin's
 *  reveal command is not path-scoped. Desktop only; failures are logged. */
export async function revealInFileManager(absPath: string): Promise<void> {
	try {
		const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
		await revealItemInDir(absPath);
	} catch (err) {
		appLogger.error("app", "Failed to reveal in file manager", { path: absPath, error: String(err) });
	}
}
