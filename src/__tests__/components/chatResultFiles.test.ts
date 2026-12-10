import { expect, it } from "vitest";
import { chatResultFileLocation, projectChatResultFiles } from "../../components/shared/chatResultFiles";

it("selects a completed file once without stripping prose, reference definitions, or an unfinished block", () => {
	const prose = "See [the report][report].\n\n[report]: https://example.test/\n\n";
	const complete = "```chat-file\n/work/artifacts/report.csv\n```\n\n";
	const incomplete = "```chat-file\n/work/pending.csv";
	const attachment = projectChatResultFiles(prose + complete + complete + incomplete);
	expect(attachment.paths).toEqual(["/work/artifacts/report.csv"]);
	expect(attachment.body).toBe(prose + "\n".repeat(8) + incomplete);
});

it("uses the phone conversation workspace when no repositories are registered, without guessing outside it", () => {
	const root = "/phone/worktree";
	expect(chatResultFileLocation(`${root}/artifacts/report.pdf`, undefined, root)).toMatchObject({
		fsRoot: root,
		filePath: "artifacts/report.pdf",
	});
	for (const path of [root, `${root}/../report.pdf`, `${root}-other/report.pdf`]) {
		expect(chatResultFileLocation(path, undefined, root), path).toBeNull();
	}
});
