#!/usr/bin/env node
// Generates src/generated/changelog.json from git: each version (tag vX.Y.Z) with its commits, for the
// «Novedades» button of the bottom bar. `npm run dev`, `npm run build` and `npm run typecheck` run it (so the
// app always ships it). The file is ignored by git.
//
// Usage: node scripts/changelog.mjs [--next <version>]
//        --next: name for the commits that don't have a tag yet (the version being built).
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { groupByVersion, LOG_FORMAT, parseLog, parseTags } from "./changelog-lib.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(repo, "src", "generated", "changelog.json");
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};

const git = (args) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], maxBuffer: 64 * 1024 * 1024 });

let data;
try {
  const commits = parseLog(git(["log", `--format=${LOG_FORMAT}`]));
  const tags = parseTags(git(["tag", "-l", "v*", "--format=%(refname:short)%1f%(objectname)%1f%(*objectname)"]));
  data = { generatedAt: new Date().toISOString(), versions: groupByVersion(commits, tags, arg("--next")) };
} catch {
  // Without git (for example, a copy without .git): empty changelog instead of breaking the build.
  data = { generatedAt: new Date().toISOString(), versions: [] };
}
fs.mkdirSync(path.dirname(out), { recursive: true });
const text = JSON.stringify(data, null, 1) + "\n";
// Don't rewrite if nothing changed (avoids extra reloads in `npm run dev`).
const strip = (s) => s.replace(/"generatedAt": "[^"]*"/, "");
const before = fs.existsSync(out) ? fs.readFileSync(out, "utf8") : "";
if (strip(before) !== strip(text)) fs.writeFileSync(out, text);
const n = data.versions.reduce((s, v) => s + v.commits.length, 0);
console.log(`changelog: ${data.versions.length} versiones, ${n} commits`);
