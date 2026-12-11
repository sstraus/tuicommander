// New backend fakes belong at the shared native IPC seam. Existing higher-level
// mocks retain their boundaries until their subject is migrated deliberately.
import { readFileSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "@typescript/typescript6";

const root = fileURLToPath(new URL("../", import.meta.url));
const baseline = JSON.parse(readFileSync(new URL("test-mock-level-baseline.json", import.meta.url), "utf8"));
const sharedMock = "src/__tests__/mocks/tauri.ts";
const found = new Map();
function scan(directory) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) { scan(path); continue; }
    const file = relative(root, path).replaceAll("\\", "/");
    // Match Vitest's src test discovery and retain coverage for test helpers.
    if (!/\.(?:test|spec)\.tsx?$/.test(file) && !/\/__tests__\/.*\.tsx?$/.test(file)) continue;
    const source = ts.createSourceFile(path, readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true);
    function visit(node) {
      if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
          && node.expression.expression.getText(source) === "vi"
          && ["mock", "doMock"].includes(node.expression.name.text)) {
        let target = node.arguments[0];
        if (target && ts.isCallExpression(target) && target.expression.kind === ts.SyntaxKind.ImportKeyword) target = target.arguments[0];
        if (target && ts.isStringLiteralLike(target)) {
          const module = target.text;
          const coreRemock = module === "@tauri-apps/api/core" && file !== sharedMock;
          if (coreRemock || /(?:^|\/)(?:invoke|transport)(?:\.[cm]?[jt]sx?)?$/.test(module)) {
            const key = `${file}|${module}`;
            found.set(key, (found.get(key) ?? 0) + 1);
          }
        }
      }
      ts.forEachChild(node, visit);
    }
    visit(source);
  }
}
scan(join(root, "src"));
for (const key of [...new Set([...found.keys(), ...Object.keys(baseline)])].sort()) {
  const observed = found.get(key) ?? 0;
  const allowed = baseline[key] ?? 0;
  if (observed > allowed) {
    console.error(`${key}: found ${observed}, baseline ${allowed}; use registerTauriCommand from the shared mocks/tauri helper`);
    process.exitCode = 1;
  } else if (Object.hasOwn(baseline, key) && (observed === 0 || observed < allowed)) {
    console.error(`${key}: found ${observed}, baseline ${allowed}; ${observed === 0 ? "remove the stale entry" : `lower the baseline to ${observed}`}`);
    process.exitCode = 1;
  }
}
if (!process.exitCode) console.log(`test mock levels: ${found.size} existing boundaries match the baseline`);
