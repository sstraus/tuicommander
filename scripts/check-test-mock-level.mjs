// New backend fakes belong at the shared native IPC seam. Existing higher-level
// mocks retain their boundaries until their subject is migrated deliberately.
import { readFileSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "@typescript/typescript6";

const root = new URL("../", import.meta.url);
const baseline = JSON.parse(readFileSync(new URL("test-mock-level-baseline.json", import.meta.url), "utf8"));
const found = {};
function scan(directory) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) { scan(path); continue; }
    if (!/\.tsx?$/.test(entry.name)) continue;
    const source = ts.createSourceFile(path, readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true);
    function visit(node) {
      if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
          && node.expression.expression.getText(source) === "vi"
          && ["mock", "doMock"].includes(node.expression.name.text)) {
        let target = node.arguments[0];
        if (target && ts.isCallExpression(target) && target.expression.kind === ts.SyntaxKind.ImportKeyword) target = target.arguments[0];
        if (target && ts.isStringLiteral(target) && /(?:^|\/)(?:invoke|transport)(?:\.[cm]?[jt]s)?$/.test(target.text)) {
          const key = `${relative(fileURLToPath(root), path).replaceAll("\\", "/")}|${target.text}`;
          found[key] = (found[key] ?? 0) + 1;
        }
      }
      ts.forEachChild(node, visit);
    }
    visit(source);
  }
}
scan(fileURLToPath(new URL("src/__tests__/", root)));
const added = Object.entries(found).filter(([key, count]) => count > (baseline[key] ?? 0));
if (added.length) {
  for (const [key] of added) console.error(`${key}: use registerTauriCommand from the shared mocks/tauri helper instead of adding another backend mock level`);
  process.exitCode = 1;
} else {
  console.log(`test mock levels: no new higher-level backend mocks (${Object.keys(found).length} existing boundaries)`);
}
