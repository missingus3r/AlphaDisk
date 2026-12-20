// Pure changelog logic (no git or files: tested in changelog.test.mjs). Same as AlphaTerm's, without the
// commit translations: the commits are shown in Spanish in every language (for now).

const US = "\x1f";
const RS = "\x1e";
/** `git log` format that parseLog understands. */
export const LOG_FORMAT = `%H${US}%h${US}%aI${US}%s${US}%b${RS}`;

/** Signature lines that add nothing to the changelog. */
const NOISE = /^(Co-Authored-By|Claude-Session|Signed-off-by):/i;

/** Commits of a `git log --format=LOG_FORMAT`: { hash, short, date, subject, body } (body without signatures). */
export function parseLog(raw) {
  return raw
    .split(RS)
    .map((r) => r.replace(/^\s+/, ""))
    .filter(Boolean)
    .map((r) => {
      const [hash, short, date, subject = "", body = ""] = r.split(US);
      const clean = body
        .split(/\r?\n/)
        .filter((l) => !NOISE.test(l.trim()))
        .join("\n")
        .trim();
      return { hash, short, date, subject: subject.trim(), body: clean };
    })
    .filter((c) => c.hash && c.subject);
}

/**
 * Version tags: lines "name<US>object<US>pointed-to object" (annotated tags point to a tag
 * object; the real commit is the third field). Only vX.Y.Z. Map commit → "X.Y.Z".
 */
export function parseTags(raw) {
  const out = new Map();
  for (const line of raw.split(/\r?\n/)) {
    const [name, obj, deref] = line.split(US);
    const m = /^v(\d+\.\d+\.\d+)$/.exec((name ?? "").trim());
    if (!m || !obj) continue;
    out.set((deref || obj).trim(), m[1]);
  }
  return out;
}

/**
 * Groups the commits (newest to oldest) by version: each tag opens its version and the commits
 * older than it, up to the previous tag, belong to that version (so the commits from before the
 * first tag go to the oldest version). What is above the newest tag is `next` (the version being
 * built) or "unreleased" (version null).
 */
export function groupByVersion(commits, tags, next, now = new Date().toISOString()) {
  const versions = [];
  let current = { version: next ?? null, date: next ? now : null, released: !!next, commits: [] };
  for (const c of commits) {
    const tagged = tags.get(c.hash);
    if (tagged) {
      if (current.commits.length) versions.push(current);
      current = { version: tagged, date: c.date, released: true, commits: [] };
    }
    current.commits.push(c);
  }
  if (current.commits.length) versions.push(current);
  return versions;
}
