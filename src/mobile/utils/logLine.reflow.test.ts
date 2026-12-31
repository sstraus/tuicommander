import { expect, it } from "vitest";
import { type LogLine, lineText, reflowDisplayLines } from "./logLine";

it("joins captured agent prose but keeps separate list items and standalone code rows", () => {
	// Paragraph and list rows quoted from the 2026-12-24 live recording for 3662:
	// ~/Gits/.tmp/mobile-prompt-wrap/live-output.json, screen rows 11–14, 16 and 18.
	// Code rows are hand-written boundary controls, not inferred prose.
	const rows = [
		"⏺ 💬 Per leggere una conversazione lunga su uno schermo piccolo conviene partire dal testo che conta: ripiegare i blocchi di codice",
		"  e i log molto lunghi, lasciando visibili le risposte principali. Il testo deve andare a capo alla larghezza del telefono, senza",
		"  scorrimento orizzontale, così ogni riga resta leggibile con un dito. Aiutano anche titoli brevi, spazi tra i messaggi e un punto",
		"  di riferimento per ritrovare subito dove si era rimasti, senza riscorrere tutto dall'inizio.",
		"",
		"  - 💬 Ingrandisci il carattere solo quando serve, perché un testo troppo grande costringe a scorrere di più e fa perdere il filo.",
		"  - 💬 Separa i messaggi con un'etichetta breve e ripiega i blocchi di codice lunghi. Così il lettore vede subito la struttura e",
		"",
		"    const width = 390;",
		"    render(width);",
	];
	const input: LogLine[] = rows.map((text) => ({ spans: [{ text }], cols: 132, wrapped: false }));

	expect(reflowDisplayLines(input).map(lineText)).toEqual([
		"⏺ 💬 Per leggere una conversazione lunga su uno schermo piccolo conviene partire dal testo che conta: ripiegare i blocchi di codice e i log molto lunghi, lasciando visibili le risposte principali. Il testo deve andare a capo alla larghezza del telefono, senza scorrimento orizzontale, così ogni riga resta leggibile con un dito. Aiutano anche titoli brevi, spazi tra i messaggi e un punto di riferimento per ritrovare subito dove si era rimasti, senza riscorrere tutto dall'inizio.",
		"",
		"  - 💬 Ingrandisci il carattere solo quando serve, perché un testo troppo grande costringe a scorrere di più e fa perdere il filo.",
		"  - 💬 Separa i messaggi con un'etichetta breve e ripiega i blocchi di codice lunghi. Così il lettore vede subito la struttura e",
		"",
		"    const width = 390;",
		"    render(width);",
	]);
});
