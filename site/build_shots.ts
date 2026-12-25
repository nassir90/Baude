#!/usr/bin/env node
/**
 * Build Baude's page for mpts.ie/apps/baude into public/apps/baude/.
 *
 * Takes the screenshot matrix (../screenshots/: <scene>-light.png and <scene>-dark.png, kept from earlier
 * renders: nothing in the repository makes these scenes now),
 * converts the scenes listed below to WebP in both themes (full size, and a smaller one for the grid),
 * makes the square card for mpts.ie/apps, writes index.html from page.html with the grid filled in, and puts the Android
 * app beside it (baude-android.apk, from android/: npm run build:apk builds it), with what the app looks at to update
 * itself (baude-android.json: the APK's versionCode and versionName, its size and sha256), the theme index
 * (themes.json, and the theme packages beside it in themes/: publishThemes) the apps look at for their themes, the
 * desktop apps' feed (baude-apps.json: publishApps), and the Rust daemon's feed (baude-daemon.json: publishDaemon) an
 * installed daemon updates itself from. Daemon tarballs and desktop app packages stay on GitHub Releases (over the
 * site's 25 MiB static asset limit), with the feeds pointing at them. `node build_shots.ts --daemon rust-v0.1.N`
 * stages both feeds: stageDaemon, stageApps.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { unzipSync } from "fflate";
import sharp from "sharp";

export const HERE = path.dirname(fileURLToPath(import.meta.url));
export const MATRIX = path.join(HERE, "..", "screenshots");
// (the release build: not debuggable (Compose runs compiled, its profiles installed), signed as the debug builds were,
// so phones with one update to it)
export const APK = path.join(HERE, "..", "android", "app", "build", "outputs", "apk", "release", "app-release.apk");
export const OUT = path.join(HERE, "public", "apps", "baude");
export const FEED = "https://mpts.ie/apps/baude/baude-android.json"; // what the app looks at, as it's live: publishApk's
// the certificate every published Android app is signed with, its SHA-256 (the deploying Mac's ~/.android/debug.keystore):
// a phone takes an update only from the one it has. The one place it's kept
export const APK_CERT = "63218ead53300c3c9205524d6cd2c4bf5121c2f7b8c69dbf35f7018ae0a07328";
// the theme packages published: kept off the repo, in this folder (BAUDE_SITE_THEMES names another), each a .baudetheme
export const THEMES_DIR = process.env.BAUDE_SITE_THEMES || path.join(os.homedir(), "projects", "baude-site-themes");
// the Rust daemon published: the release stageDaemon took, kept off the repo here (BAUDE_SITE_DAEMON names another);
// its tarballs stay on GitHub's release (over the site's 25 MiB static asset limit), the feed pointing at them
export const DAEMON_DIR = process.env.BAUDE_SITE_DAEMON || path.join(os.homedir(), "projects", "baude-site-daemon");
export const DAEMON_FEED = "https://mpts.ie/apps/baude/baude-daemon.json"; // what installed daemons look at, as it's live
// the desktop apps published (baude-apps.json: client-core app_update.rs reads it), staged here by --daemon; their
// packages stay on GitHub's release (each over the site's 25 MiB file limit), the feed pointing at them
export const APPS_DIR = process.env.BAUDE_SITE_APPS || path.join(os.homedir(), "projects", "baude-site-apps");
export const APPS_FEED = "https://mpts.ie/apps/baude/baude-apps.json"; // what installed apps look at, as it's live
export const RELEASES_API = "https://api.github.com/repos/nassir90/Baude/releases/tags";
export const DAEMON_TARGETS = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
] as const;
// what goes into the daemon: its version code counts main's commits (rust-next's before it was retired: an ancestor of main, so the count only grows) (not merges) that change these, as the APK's
// versionCode counts android/'s; DAEMON_FROM is added, for if what's counted ever has to change and the count drop
export const DAEMON_PATHS = ["rust", "schema"] as const;
export const DAEMON_FROM = 0;
export const THEMES = ["light", "dark"] as const;
export const GRID_WIDTH = 760; // the grid's image width: two columns on a 1040px page, sharp on 2x screens

const THEME_PACKAGE_MAX = 64 * 1024 * 1024;
const THEME_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9 _-]{0,39}$/;
const SHA256_RE = /^[0-9a-f]{64}$/;

// [scene in the matrix, caption], in the order they appear on the page
export const SHOTS: ReadonlyArray<readonly [string, string]> = [
  ["02-turn-complete", "A finished turn: thinking, the reply in markdown, a tool call, and what it cost"],
  ["29-tool-group-open", "Tool calls in a row fold into one line; open it for each call, a line each, its Command and Output a click away"],
  ["10-permission-bash", "Manual mode asks before each call, shown as what it means: a command and its description"],
  ["11-permission-edit", "An edit to approve, as a red and green diff"],
  ["14-permission-mcp", "MCP tools under friendly names, their fields as rows"],
  ["20-tool-views", "Readable tool calls: Read, Grep, Glob, a to-do list, a subagent"],
  ["21-output-text", "Commands and their output, in separate sections"],
  ["21b-output-long", "Long output scrolls in its own pane instead of pages of chat"],
  ["22-output-error", "A failing command, marked as such"],
  ["25-image-read", "When Claude reads an image, the card is just the image"],
  ["26-image-viewer", "Click any image for a full-window view; ← and → step through the chat's images"],
  ["30-markdown-gallery", "Markdown: headings, lists, quotes, code blocks, tables"],
  ["35-table-wide", "A table wider than the chat scrolls sideways instead of squashing its columns"],
  ["36-auto-links", "Links, artifacts by their titles, and file paths that open in your editor at the line"],
  ["32-user-bubble", "Your messages, with markdown and attachments"],
  ["40-composer-markdown", "The input box previews markdown as you type"],
  ["42-composer-attachments", "Attach images, PDFs and files with +, paste or drag and drop"],
];

export const CARD = {
  name: "02-turn-complete",
  theme: "dark",
  box: [0, 0, 760, 760] as const, // left, top, right, bottom (square still on mpts.ie/apps)
};

export interface DaemonEntry {
  target: string;
  versionCode: number;
  versionName: string;
  file: string;
  size: number;
  sha256: string;
}

export interface DaemonFeed {
  daemons: DaemonEntry[];
}

export interface ThemeEntry {
  name: string;
  title: string;
  version: string;
  description: string;
  baude: { wire_min?: number; wire_max?: number };
  format: number;
  size: number;
  sha256: string;
  url: string;
}

/** A reason to stop, thrown (not process.exit) so finally blocks still clean up their staging folders. */
class Stop extends Error {}

function die(message: string): never {
  throw new Stop(message);
}

function roundHalfEven(x: number): number {
  const f = Math.floor(x);
  const d = x - f;
  if (d === 0.5) return f % 2 === 0 ? f : f + 1;
  return Math.round(x);
}

function htmlEscape(s: string): string {
  return s
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#x27;");
}

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isInt(v: unknown): v is number {
  return typeof v === "number" && Number.isInteger(v);
}

function sha256Of(filePath: string): string {
  const hash = createHash("sha256");
  const fd = fs.openSync(filePath, "r");
  const buf = Buffer.allocUnsafe(1 << 20);
  try {
    for (;;) {
      const n = fs.readSync(fd, buf, 0, buf.length, null);
      if (n === 0) break;
      hash.update(buf.subarray(0, n));
    }
  } finally {
    fs.closeSync(fd);
  }
  return hash.digest("hex");
}

function readThemeManifest(filePath: string): Record<string, unknown> {
  if (fs.statSync(filePath).size > THEME_PACKAGE_MAX) {
    throw new Error(`A theme package is at most ${THEME_PACKAGE_MAX / (1024 * 1024)} MB.`);
  }
  const bytes = fs.readFileSync(filePath);
  let pathError: Error | null = null;
  let unzipped: Record<string, Uint8Array>;
  try {
    unzipped = unzipSync(bytes, {
      filter(file) {
        const parts = file.name.replaceAll("\\", "/").split("/");
        if (file.name.startsWith("/") || parts.includes("..")) {
          pathError = new Error(`${file.name}: a package's files stay inside it.`);
          return false;
        }
        return file.name === "manifest.json";
      },
    });
  } catch {
    if (pathError) throw pathError;
    throw new Error("A theme package is a zip file.");
  }
  if (pathError) throw pathError;
  const raw = unzipped["manifest.json"];
  if (!raw) {
    throw new Error("A theme package has a manifest.json at its top.");
  }
  const manifest: unknown = JSON.parse(Buffer.from(raw).toString("utf8"));
  if (!isPlainObject(manifest)) {
    throw new Error("manifest.json is an object.");
  }
  if (typeof manifest.name !== "string" || !THEME_NAME_RE.test(manifest.name)) {
    throw new Error("A theme's name is 1 to 40 letters, digits, spaces, - or _, starting with a letter or digit.");
  }
  return manifest;
}

export async function webp(src: string, dest: string, width?: number): Promise<[number, number]> {
  const img = sharp(src).removeAlpha();
  const meta = await img.metadata();
  if (!meta.width || !meta.height) {
    throw new Error(`couldn't read dimensions of ${src}`);
  }
  let outW = meta.width;
  let outH = meta.height;
  let pipelineImg = img;
  if (width && meta.width > width) {
    outW = width;
    outH = roundHalfEven((meta.height * width) / meta.width);
    pipelineImg = pipelineImg.resize(outW, outH, { kernel: sharp.kernel.lanczos3 });
  }
  await pipelineImg.webp({ quality: 86, effort: 6 }).toFile(dest);
  return [outW, outH];
}

export async function readLive(live: string, what: string): Promise<unknown | null> {
  let res: Response;
  try {
    res = await fetch(live, {
      headers: { "Cache-Control": "no-cache", "User-Agent": "baude-site-build" },
      signal: AbortSignal.timeout(30_000),
    });
  } catch (e) {
    die(`not publishing ${what}: couldn't read ${live}: ${e}`);
  }
  if (res.status === 404) return null;
  if (!res.ok) {
    die(`not publishing ${what}: couldn't read ${live}: HTTP ${res.status} ${res.statusText}`);
  }
  try {
    return await res.json();
  } catch (e) {
    die(`not publishing ${what}: couldn't read ${live}: ${e}`);
  }
}

/** The SHA-256 of the certificate an APK is signed with, as the Android SDK's apksigner has it. */
export function certificateOf(apk: string): string {
  const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT || path.join(os.homedir(), "Library", "Android", "sdk");
  const tools = path.join(sdk, "build-tools");
  const versions = fs.existsSync(tools) ? fs.readdirSync(tools).filter((v) => fs.existsSync(path.join(tools, v, "apksigner"))) : [];
  const newest = versions.sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
  if (!newest) die(`not publishing the Android app: no apksigner in ${tools} to check what it's signed with (ANDROID_HOME?)`);
  const ran = spawnSync(path.join(tools, newest, "apksigner"), ["verify", "--print-certs", apk], { encoding: "utf8" });
  const found = [...(ran.stdout ?? "").matchAll(/certificate SHA-256 digest: ([0-9a-f]{64})/g)].map((m) => m[1]);
  if (ran.status !== 0 || found.length !== 1) {
    die(`not publishing the Android app: couldn't read what it's signed with: ${ran.error ?? (ran.stderr || ran.stdout)}`);
  }
  return found[0];
}

export async function publishApk(
  builtApk: string,
  out: string,
  live: string | null = FEED,
  signedWith: (apk: string) => string = certificateOf,
): Promise<void> {
  const metaPath = path.join(path.dirname(builtApk), "output-metadata.json");
  const meta = JSON.parse(fs.readFileSync(metaPath, "utf8")) as {
    elements: Array<{ versionCode: number; versionName: string }>;
  };
  const built = meta.elements[0];
  const code = built.versionCode;
  const name = built.versionName;
  if (!/^[0-9a-f]{4,40}$/.test(name)) {
    die(
      `not publishing the Android app built as ${name}: build it from a clean checkout ` +
        "(android/ and schema/ committed)",
    );
  }
  const cert = signedWith(builtApk);
  if (cert !== APK_CERT) {
    die(
      `not publishing the Android app: it's signed with ${cert}, not ${APK_CERT}: no phone that has it could update ` +
        "(built on another machine than the one that deploys?)",
    );
  }
  if (live) {
    const liveData = await readLive(live, "the Android app");
    let was = 0;
    if (liveData !== null) {
      if (!isPlainObject(liveData) || typeof liveData.versionCode !== "number") {
        die(`not publishing the Android app: couldn't read ${live}: invalid versionCode`);
      }
      was = liveData.versionCode;
    }
    if (code < was) {
      die(
        `not publishing the Android app: its versionCode ${code} is below the live one's, ${was} ` +
          "(an older checkout, or a branch behind main?)",
      );
    }
    if (code === was) {
      console.log(`the Android app is versionCode ${code}, as the live one is: phones won't update`);
    }
  }
  const apk = path.join(out, "baude-android.apk");
  fs.copyFileSync(builtApk, apk);
  const feed = {
    versionCode: code,
    versionName: name,
    apk: path.basename(apk),
    size: fs.statSync(apk).size,
    sha256: sha256Of(apk),
  };
  fs.writeFileSync(path.join(out, "baude-android.json"), `${JSON.stringify(feed, null, 1)}\n`, "utf8");
}

/** The live feed's daemons, each target's (none if there's no feed yet). */
async function liveDaemons(live: string | null, what: string): Promise<Map<string, DaemonEntry>> {
  const feed = live ? await readLive(live, what) : null;
  const found = new Map<string, DaemonEntry>();
  if (feed === null) return found;
  if (!isPlainObject(feed)) {
    die(`not publishing ${what}: couldn't read ${live}: expected an object`);
  }
  const daemons = feed.daemons ?? [];
  if (!Array.isArray(daemons)) {
    die(`not publishing ${what}: couldn't read ${live}: expected daemons list`);
  }
  for (const d of daemons) {
    if (!isPlainObject(d) || typeof d.versionCode !== "number") {
      die(`not publishing ${what}: couldn't read ${live}: invalid daemon entry`);
    }
    found.set(String(d.target), d as unknown as DaemonEntry);
  }
  return found;
}

const highest = (daemons: Iterable<{ versionCode: number }>): number =>
  Math.max(0, ...[...daemons].map((d) => d.versionCode));

interface ReleaseAsset {
  /** GitHub's own checksum of it, "sha256:…". */
  digest?: string;
  name: string;
  size: number;
  browser_download_url: string;
}

interface ReleaseInfo {
  tag_name?: string;
  assets: ReleaseAsset[];
  published_at?: string;
  html_url?: string;
  body?: string;
}

async function fetchRelease(tag: string, api: string, what: string): Promise<ReleaseInfo> {
  try {
    const res = await fetch(`${api}/${tag}`, {
      headers: { "User-Agent": "baude-site-build" },
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status} ${res.statusText}`);
    const release = (await res.json()) as Partial<ReleaseInfo>;
    if (!Array.isArray(release.assets)) throw new Error("missing assets list");
    return release as ReleaseInfo;
  } catch (e) {
    die(`not publishing ${what}: couldn't list its packages: ${e}`);
  }
}

const releaseNumber = (tag: string | undefined): number => Number(/^rust-v0\.1\.(\d+)$/.exec(tag ?? "")?.[1] ?? -1);

/** Release tag, then main's releases before it, newest first. A release's packages are added as each is built, the
 * slowest long after the rest, so a target it hasn't got yet is taken from the newest one that has it. (Only tag
 * itself if GitHub's list can't be read: the live feed's then stands for what it lacks.) */
async function releasesTo(tag: string, api: string, what: string): Promise<ReleaseInfo[]> {
  const first = { ...(await fetchRelease(tag, api, what)), tag_name: tag };
  try {
    const res = await fetch(`${api.replace(/\/tags\/?$/, "")}?per_page=100`, {
      headers: { "User-Agent": "baude-site-build" },
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) return [first];
    const before = ((await res.json()) as ReleaseInfo[])
      .filter((r) => Array.isArray(r.assets) && releaseNumber(r.tag_name) >= 0 && releaseNumber(r.tag_name) < releaseNumber(tag))
      .sort((a, b) => releaseNumber(b.tag_name) - releaseNumber(a.tag_name));
    return [first, ...before];
  } catch {
    return [first];
  }
}

/** An asset whose checksum, read from the .sha256 beside it, isn't GitHub's own of it: it's being replaced, or was
 * uploaded wrong, and nobody could install it. */
const mismatched = (asset: ReleaseAsset, sha256: string): boolean =>
  asset.digest?.startsWith("sha256:") === true && asset.digest.slice("sha256:".length).toLowerCase() !== sha256;

async function fetchSha256(url: string, label: string, what: string): Promise<string> {
  try {
    const res = await fetch(url, {
      headers: { "User-Agent": "baude-site-build" },
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status} ${res.statusText}`);
    const sha256 = ((await res.text()).trim().split(/\s+/)[0] ?? "").toLowerCase();
    if (!SHA256_RE.test(sha256)) throw new Error("not a sha256");
    return sha256;
  } catch (e) {
    die(`not publishing ${what}: ${label}.sha256: ${e}`);
  }
}

export interface StageDaemonOptions {
  folder?: string;
  live?: string | null;
  repo?: string;
  api?: string;
  built?: string | null;
}

export async function stageDaemon(tag: string, options: StageDaemonOptions = {}): Promise<void> {
  const folder = options.folder ?? DAEMON_DIR;
  const live = options.live !== undefined ? options.live : DAEMON_FEED;
  const repo = options.repo ?? path.join(HERE, "..");
  const api = options.api ?? RELEASES_API;
  const built = options.built ?? null;

  const what = `the Rust daemon of ${tag}`;
  const m = /^rust-v(\d+\.\d+\.\d+)$/.exec(tag);
  if (!m && !built) {
    die(`not publishing ${tag}: give a release of main's, rust-v0.1.N (not a PR's -dev build)`);
  }

  function git(...argv: string[]): string {
    try {
      return execFileSync("git", ["-C", repo, ...argv], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      }).trim();
    } catch (e) {
      const err = e as { stderr?: string; stdout?: string; message?: string };
      const detail = (err.stderr || err.stdout || err.message || String(e)).trim();
      die(`not publishing ${what}: git ${argv[0]}: ${detail}`);
    }
  }

  const fetchArgs = ["fetch", "--quiet", "origin", "+refs/heads/main:refs/remotes/origin/main"];
  if (m) fetchArgs.push(`+refs/tags/${tag}:refs/tags/${tag}`);
  git(...fetchArgs);

  if (git("rev-parse", "--is-shallow-repository") !== "false") {
    die(`not publishing ${what}: ${repo} is a shallow checkout: its version code can't be counted`);
  }
  // (what a release's daemon is called: its version code, and its commit)
  function versionOf(of: string): { code: number; name: string } {
    const commit = git("rev-parse", `${of}^{commit}`);
    const ancestor = spawnSync("git", ["-C", repo, "merge-base", "--is-ancestor", commit, "origin/main"], {
      stdio: "ignore",
    });
    if (ancestor.status !== 0) {
      die(`not publishing ${what}: ${commit.slice(0, 12)} isn't on main`);
    }
    const count = git("rev-list", "--count", "--no-merges", "--full-history", commit, "--", ...DAEMON_PATHS);
    return { code: DAEMON_FROM + Number(count), name: git("rev-parse", "--short", commit) };
  }
  const { code, name } = versionOf(tag);
  const were = await liveDaemons(live, what);
  const was = highest(were.values());
  if (code < was) {
    die(`not publishing ${what}: its versionCode ${code} is below the live one's, ${was}`);
  }
  if (code === was) {
    console.log(`${tag}'s daemon is versionCode ${code}, as the live one is: installed daemons won't update`);
  }

  const absFolder = path.resolve(folder);
  const parent = path.dirname(absFolder);
  fs.mkdirSync(parent, { recursive: true });
  const staged = fs.mkdtempSync(path.join(parent, ".daemon-"));
  let targetCount = 0;
  try {
    const daemons: DaemonEntry[] = [];
    if (built) {
      for (const target of DAEMON_TARGETS) {
        const files = fs
          .readdirSync(built)
          .filter((f) => f.startsWith("baude-daemon-") && f.endsWith(`-${target}.tar.gz`))
          .sort();
        if (files.length === 0) continue;
        const file = files[files.length - 1];
        const destPath = path.join(staged, file);
        fs.copyFileSync(path.join(built, file), destPath);
        daemons.push({
          target,
          versionCode: code,
          versionName: name,
          file,
          size: fs.statSync(destPath).size,
          sha256: sha256Of(destPath),
        });
      }
      if (daemons.length === 0) {
        die(`not publishing ${what}: no baude-daemon-*-<target>.tar.gz in ${built}`);
      }
    } else {
      const releases = await releasesTo(tag, api, what);
      let missing = "";
      for (const target of DAEMON_TARGETS) {
        let entry: DaemonEntry | undefined;
        for (const release of releases) {
          const from = release.tag_name as string;
          const file = `baude-daemon-${from.slice("rust-v".length)}-${target}.tar.gz`;
          const asset = release.assets.find((a) => a.name === file);
          const sums = release.assets.find((a) => a.name === `${file}.sha256`);
          if (!asset || !sums) {
            missing ||= `missing ${asset ? `${file}.sha256` : file} in release ${from}`;
            continue;
          }
          if (!asset.browser_download_url.startsWith("https://") || !isInt(asset.size) || asset.size <= 0) {
            die(`not publishing ${what}: ${file} has invalid release metadata`);
          }
          if (from !== tag) git("fetch", "--quiet", "origin", `+refs/tags/${from}:refs/tags/${from}`);
          const version = from === tag ? { code, name } : versionOf(from);
          const sha256 = await fetchSha256(sums.browser_download_url, file, what);
          if (mismatched(asset, sha256)) {
            missing ||= `${file} in release ${from} isn't what its .sha256 says`;
            continue;
          }
          entry = {
            target,
            versionCode: version.code,
            versionName: version.name,
            file: asset.browser_download_url,
            size: asset.size,
            sha256,
          };
          if (from !== tag) console.log(`${tag} has no daemon for ${target} yet: ${from}'s`);
          break;
        }
        // (never one older than what's live)
        const now = were.get(target);
        if (now?.file?.startsWith("https://") && now.versionCode > (entry?.versionCode ?? -1)) entry = now;
        if (entry) daemons.push(entry);
      }
      if (daemons.length === 0) {
        die(`not publishing ${what}: ${missing}`);
      }
    }
    targetCount = daemons.length;
    fs.writeFileSync(path.join(staged, "baude-daemon.json"), `${JSON.stringify({ daemons }, null, 1)}\n`, "utf8");
    if (fs.existsSync(absFolder)) {
      fs.rmSync(absFolder, { recursive: true, force: true });
    }
    fs.renameSync(staged, absFolder);
  } finally {
    if (fs.existsSync(staged)) {
      fs.rmSync(staged, { recursive: true, force: true });
    }
  }
  console.log(`${what}: versionCode ${code} (${name}), ${targetCount} targets -> ${folder}; the site's next build publishes it`);
}

interface AppEntry {
  app: string;
  target: string;
  versionCode: number;
  versionName: string;
  file: string;
  size: number;
  sha256: string;
  /** What's said of its release, so an app can say what it's updating to (BaudeInternal#701; optional: older apps
   * read the feed without them): the commit it was cut on (40 hex), when it was published, its page, what's new. */
  commit?: string;
  publishedAt?: string;
  releaseUrl?: string;
  notes?: string;
}

/** The desktop app's targets. */
const APP_TARGETS = [...DAEMON_TARGETS, "x86_64-pc-windows-msvc"] as const;

/** The most of a release's notes the feed carries. */
const NOTES_MOST = 600;

/** What a release says till all its packages are built (rust-one-package.yml). */
const NOTES_LATER = "Its packages are added as each is built.";

/** What's new in a release, in short: its own notes (GitHub's), else the subjects of the commits since the release
 * before it (git, where this checkout has both tags), at most NOTES_MOST characters; undefined for none. */
function releaseNotes(body: string | undefined, tag: string): string | undefined {
  // (CI's notes: a "## Merged since rust-v0.1.M" list, then a table of the builds: the list only, unless it's empty)
  const merged = /^##\s*Merged since[^\n]*\n([\s\S]*?)(?=^##\s|$(?![\s\S]))/m.exec(body ?? "");
  let notes = (merged ? merged[1] : (body ?? "")).trim();
  if (/^-?\s*No PRs merged\.?$/i.test(notes) || notes.includes("| App |") || notes === NOTES_LATER) notes = "";
  if (!notes) {
    try {
      const tags = execFileSync("git", ["tag", "--list", "rust-v*", "--sort=-v:refname", "--merged", tag], { encoding: "utf8" })
        .split("\n").map((t) => t.trim()).filter((t) => t && t !== tag);
      const range = tags[0] ? `${tags[0]}..${tag}` : tag;
      notes = execFileSync("git", ["log", "--no-merges", "--format=- %s", "-n", "5", range], { encoding: "utf8" }).trim();
    } catch {
      notes = "";
    }
  }
  if (!notes) return undefined;
  return notes.length > NOTES_MOST ? `${notes.slice(0, NOTES_MOST - 1).trimEnd()}…` : notes;
}

/** The commit a release's tag is on (40 hex): GitHub's word for it, else this checkout's; undefined if neither says. */
async function releaseCommit(tag: string, api: string): Promise<string | undefined> {
  const repo = api.replace(/\/releases\/tags\/?$/, "");
  try {
    const res = await fetch(`${repo}/commits/${encodeURIComponent(tag)}`, { signal: AbortSignal.timeout(30_000) });
    if (res.ok) {
      const sha = String(((await res.json()) as { sha?: string }).sha ?? "").toLowerCase();
      if (/^[0-9a-f]{40}$/.test(sha)) return sha;
    }
  } catch {
    // (GitHub not reachable for it: the checkout's tag asked instead)
  }
  try {
    const sha = execFileSync("git", ["rev-parse", `${tag}^{commit}`], { encoding: "utf8" }).trim().toLowerCase();
    return /^[0-9a-f]{40}$/.test(sha) ? sha : undefined;
  } catch {
    return undefined;
  }
}

/** The desktop apps of release tag (rust-v0.1.N): each baude-gpui-<version>-<target> package with its .sha256
 * beside it, listed in APPS_DIR/baude-apps.json, its file the release's address. versionCode: the version as one
 * number (0.1.N: 1000 + N), rising with each release. */
export async function stageApps(tag: string, folder: string = APPS_DIR, api: string = RELEASES_API, live: string | null = APPS_FEED): Promise<number> {
  if (!/^rust-v\d+\.\d+\.\d+$/.test(tag)) die(`not publishing the apps of ${tag}: give a release of main's, rust-v0.1.N`);
  const what = `the apps of ${tag}`;
  const releases = await releasesTo(tag, api, what);
  // (each target's from the newest release that has it: see releasesTo)
  const taken = new Map<string, AppEntry>();
  for (const release of releases) {
    if (taken.size && release !== releases[0] && APP_TARGETS.every((t) => taken.has(t))) break;
    for (const app of await appsOf(release, new Set(taken.keys()), api, what)) {
      taken.set(app.target, app);
      if (release !== releases[0]) console.log(`${tag} has no app for ${app.target} yet: ${release.tag_name}'s`);
    }
  }
  // (never one older than what's live, nor one fewer)
  const feed = live && taken.size ? await readLive(live, what) : null;
  for (const was of isPlainObject(feed) && Array.isArray(feed.apps) ? (feed.apps as AppEntry[]) : []) {
    if (was.file?.startsWith("https://") && was.versionCode > (taken.get(was.target)?.versionCode ?? -1)) taken.set(was.target, was);
  }
  const apps = [...taken.values()].sort((a, b) => (a.target < b.target ? -1 : 1));
  // (no release with the apps' checksums (before they were written): the feed left as it was, not emptied)
  if (apps.length === 0) {
    console.log(`the apps of ${tag}: no packages with a .sha256 beside them; baude-apps.json left as it was`);
    return 0;
  }
  fs.mkdirSync(folder, { recursive: true });
  fs.writeFileSync(path.join(folder, "baude-apps.json"), `${JSON.stringify({ apps }, null, 1)}\n`, "utf8");
  console.log(`the apps of ${tag}: ${apps.length} packages -> ${folder}; the site's next build publishes them`);
  return apps.length;
}

/** One release's desktop app packages that have their .sha256, but for the targets in had. */
async function appsOf(release: ReleaseInfo, had: Set<string>, api: string, what: string): Promise<AppEntry[]> {
  const tag = release.tag_name as string;
  const version = tag.slice("rust-v".length);
  const [major, minor, patch] = version.split(".").map(Number);
  const versionCode = major * 1_000_000 + minor * 1_000 + patch;
  const pattern = new RegExp(`^baude-(gpui)-${version.replace(/\./g, "\\.")}-(.+?)\\.(zip|tar\\.gz)$`);
  const assets = release.assets.filter((a) => !had.has(pattern.exec(a.name)?.[2] ?? ""));
  if (!assets.some((a) => pattern.test(a.name))) return [];
  const named = new Map(assets.map((a) => [a.name, a]));
  // (what's said of the release, the same for each of its packages: what an app shows as it offers it)
  const said: Pick<AppEntry, "commit" | "publishedAt" | "releaseUrl" | "notes"> = {};
  const commit = await releaseCommit(tag, api);
  if (commit) said.commit = commit;
  if (release.published_at) said.publishedAt = release.published_at;
  if (release.html_url?.startsWith("https://")) said.releaseUrl = release.html_url;
  const notes = releaseNotes(release.body, tag);
  if (notes) said.notes = notes;
  const apps: AppEntry[] = [];
  for (const a of assets) {
    const found = pattern.exec(a.name);
    const sums = named.get(`${a.name}.sha256`);
    if (!found || !sums) continue;
    if (!a.browser_download_url.startsWith("https://") || !isInt(a.size) || a.size <= 0) {
      die(`not publishing ${what}: ${a.name} has invalid release metadata`);
    }
    const sha256 = await fetchSha256(sums.browser_download_url, a.name, what);
    if (mismatched(a, sha256)) continue;
    apps.push({ app: found[1], target: found[2], versionCode, versionName: version, file: a.browser_download_url, size: a.size, sha256, ...said });
  }
  return apps;
}

/** The staged apps' feed onto the site (their packages stay on GitHub). */
export function publishApps(folder: string, out: string): number {
  const feed = path.join(folder, "baude-apps.json");
  const dest = path.join(out, "baude-apps.json");
  if (!fs.existsSync(feed)) {
    if (fs.existsSync(dest)) fs.unlinkSync(dest);
    return 0;
  }
  const apps = (JSON.parse(fs.readFileSync(feed, "utf8")) as { apps: AppEntry[] }).apps;
  fs.copyFileSync(feed, dest);
  return apps.length;
}

/** The staged daemon's feed onto the site (release tarballs stay on GitHub; local --built tarballs are copied beside it). */
export async function publishDaemon(
  folder: string,
  out: string,
  live: string | null = DAEMON_FEED,
): Promise<DaemonFeed | null> {
  for (const f of fs.readdirSync(out)) {
    if (f === "baude-daemon.json" || (f.startsWith("baude-daemon-") && f.endsWith(".tar.gz"))) {
      fs.unlinkSync(path.join(out, f));
    }
  }
  const feedPath = path.join(folder, "baude-daemon.json");
  let raw: string;
  try {
    raw = fs.readFileSync(feedPath, "utf8");
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return null;
    die(`not publishing the Rust daemon: ${feedPath}: ${e}`);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (e) {
    die(`not publishing the Rust daemon: ${feedPath}: ${e}`);
  }
  const what = "the Rust daemon";
  if (!isPlainObject(parsed) || !Array.isArray(parsed.daemons) || parsed.daemons.length === 0) {
    die(`not publishing ${what}: ${feedPath} has no daemon entries`);
  }
  const daemons: DaemonEntry[] = [];
  for (const d of parsed.daemons) {
    if (
      !isPlainObject(d) ||
      typeof d.target !== "string" ||
      !d.target ||
      !isInt(d.versionCode) ||
      d.versionCode < 0 ||
      typeof d.versionName !== "string" ||
      typeof d.file !== "string" ||
      !d.file ||
      !isInt(d.size) ||
      d.size <= 0 ||
      typeof d.sha256 !== "string" ||
      !SHA256_RE.test(d.sha256)
    ) {
      die(`not publishing ${what}: ${feedPath} has an invalid daemon entry`);
    }
    daemons.push(d as unknown as DaemonEntry);
  }
  const feed: DaemonFeed = { daemons };
  const code = highest(feed.daemons);
  const were = await liveDaemons(live, what);
  const was = highest(were.values());
  if (code < was) {
    die(
      `not publishing ${what}: its versionCode ${code} is below the live one's, ${was} ` +
        `(an older release in ${folder}?)`,
    );
  }
  for (const [target, now] of were) {
    const next = feed.daemons.find((d) => d.target === target);
    if (!next || next.versionCode < now.versionCode) {
      die(
        `not publishing ${what}: ${next ? `${target}'s versionCode ${next.versionCode} is below` : `it has none for ${target}, and`} ` +
          `the live one's${next ? "," : " is"} ${now.versionCode} (${folder} is out of date: stage the release again)`,
      );
    }
  }
  for (const d of feed.daemons) {
    if (d.file.startsWith("https://")) {
      // (release tarball stays on GitHub Releases; never copied into public/apps/baude/)
      continue;
    }
    if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(d.file)) {
      die(`not publishing ${what}: ${d.file} must use https://`);
    }
    const base = path.basename(d.file);
    if (base !== d.file) {
      die(`not publishing ${what}: ${d.file} must be a filename or https:// URL`);
    }
    const src = path.join(folder, base);
    if (!fs.existsSync(src) || !fs.statSync(src).isFile() || fs.statSync(src).size !== d.size || sha256Of(src) !== d.sha256) {
      die(`not publishing ${what}: ${src} isn't the size and sha256 baude-daemon.json says`);
    }
    fs.copyFileSync(src, path.join(out, base));
  }
  fs.copyFileSync(feedPath, path.join(out, "baude-daemon.json"));
  return feed;
}

export function publishThemes(folder: string, out: string): ThemeEntry[] {
  const found =
    folder && fs.existsSync(folder) && fs.statSync(folder).isDirectory()
      ? fs
          .readdirSync(folder)
          .filter((f) => f.endsWith(".baudetheme"))
          .sort()
      : [];
  const dest = path.join(out, "themes");
  if (fs.existsSync(dest)) {
    fs.rmSync(dest, { recursive: true, force: true });
  }
  fs.mkdirSync(dest, { recursive: true });
  const listed: ThemeEntry[] = [];
  for (const f of found) {
    const src = path.join(folder, f);
    let m: Record<string, unknown>;
    try {
      m = readThemeManifest(src);
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      die(`not publishing the themes: ${f}: ${msg}`);
    }
    const version = m.version ? String(m.version) : "";
    if (!version) {
      die(`not publishing the themes: ${f}'s manifest gives no version`);
    }
    const themeName = m.name as string;
    const destName = `${themeName}-${version}.baudetheme`.replaceAll(" ", "-");
    const destPath = path.join(dest, destName);
    fs.copyFileSync(src, destPath);
    const sha = sha256Of(destPath);
    const compatRaw = isPlainObject(m.baude) ? m.baude : {};
    const baude: { wire_min?: number; wire_max?: number } = {};
    if (isInt(compatRaw.wire_min)) baude.wire_min = compatRaw.wire_min;
    if (isInt(compatRaw.wire_max)) baude.wire_max = compatRaw.wire_max;
    listed.push({
      name: themeName,
      title: m.title ? String(m.title) : themeName,
      version,
      description: m.description ? String(m.description) : "",
      baude,
      format: isInt(m.format) ? m.format : 1,
      size: fs.statSync(destPath).size,
      sha256: sha,
      url: `themes/${destName}`,
    });
  }
  fs.writeFileSync(path.join(out, "themes.json"), `${JSON.stringify({ themes: listed }, null, 1)}\n`, "utf8");
  return listed;
}

export interface BuildOptions {
  matrix?: string;
  apk?: string;
  out?: string;
  live?: string | null;
  daemonDir?: string;
  daemonLive?: string | null;
  themesDir?: string;
  appsDir?: string;
}

export async function main(options: BuildOptions = {}): Promise<void> {
  const matrix = options.matrix ?? MATRIX;
  const apk = options.apk ?? APK;
  const out = options.out ?? OUT;
  const live = options.live !== undefined ? options.live : FEED;
  const daemonDir = options.daemonDir ?? DAEMON_DIR;
  const daemonLive = options.daemonLive !== undefined ? options.daemonLive : DAEMON_FEED;
  const themesDir = options.themesDir ?? THEMES_DIR;

  const missing: string[] = [];
  for (const [name] of SHOTS) {
    for (const t of THEMES) {
      const file = `${name}-${t}.png`;
      if (!fs.existsSync(path.join(matrix, file))) missing.push(file);
    }
  }
  if (missing.length > 0) {
    die(
      `missing from ${path.normalize(matrix)}: ${missing.join(", ")}\n` +
        "nothing in the repository renders these scenes now: copy the pictures there from a machine that has them",
    );
  }

  const shots = path.join(out, "shots");
  fs.mkdirSync(shots, { recursive: true });
  const items: string[] = [];
  for (const [name, caption] of SHOTS) {
    let small: [number, number] = [0, 0];
    for (const t of THEMES) {
      const src = path.join(matrix, `${name}-${t}.png`);
      await webp(src, path.join(shots, `${name}-${t}.webp`));
      small = await webp(src, path.join(shots, `${name}-${t}-sm.webp`), GRID_WIDTH);
    }
    const cap = htmlEscape(caption);
    items.push(
      `    <figure class="shot"><a href="shots/${name}-light.webp" data-name="${name}">` +
        `<img src="shots/${name}-light-sm.webp" width="${small[0]}" height="${small[1]}" alt="${cap}" ` +
        `loading="lazy" decoding="async"></a><figcaption>${cap}</figcaption></figure>`,
    );
  }

  const [left, top, right, bottom] = CARD.box;
  await sharp(path.join(matrix, `${CARD.name}-${CARD.theme}.png`))
    .removeAlpha()
    .extract({ left, top, width: right - left, height: bottom - top })
    .resize(720, 720, { kernel: sharp.kernel.lanczos3 })
    .jpeg({ quality: 88, progressive: true, optimiseCoding: true })
    .toFile(path.join(out, "card.jpg"));

  const page = fs.readFileSync(path.join(HERE, "page.html"), "utf8").replace("<!-- SHOTS -->", items.join("\n"));
  fs.writeFileSync(path.join(out, "index.html"), page, "utf8");

  if (!fs.existsSync(apk)) {
    die(`missing ${path.normalize(apk)}: run npm run build:apk first`);
  }
  await publishApk(apk, out, live);

  const daemon = await publishDaemon(daemonDir, out, daemonLive);
  console.log(
    daemon
      ? `the Rust daemon, versionCode ${highest(daemon.daemons)} -> baude-daemon.json`
      : `no Rust daemon published (none staged in ${daemonDir}: node build_shots.ts --daemon rust-v0.1.N)`,
  );

  const apps = publishApps(options.appsDir ?? APPS_DIR, out);
  console.log(`${apps} desktop app packages -> baude-apps.json`);

  const themes = publishThemes(themesDir, out);
  console.log(`${themes.length} theme packages -> themes.json`);

  let total = 0;
  for (const n of fs.readdirSync(shots)) {
    total += fs.statSync(path.join(shots, n)).size;
  }
  console.log(`${SHOTS.length} screenshots in two themes (${(total / 1e6).toFixed(1)} MB) -> ${path.relative(HERE, out)}`);
}

const isMain =
  process.argv[1] !== undefined &&
  fs.realpathSync(fileURLToPath(import.meta.url)) === fs.realpathSync(path.resolve(process.argv[1]));

if (isMain) {
  process.on("uncaughtException", (e) => {
    if (e instanceof Stop) {
      console.error(e.message);
      process.exit(1);
    }
    throw e;
  });
  const args = process.argv.slice(2);
  if (args.length === 2 && args[0] === "--daemon") {
    await stageDaemon(args[1]);
    await stageApps(args[1]);
  } else if (args.length === 4 && args[0] === "--daemon" && args[2] === "--built") {
    await stageDaemon(args[1], { built: args[3] });
  } else if (args.length > 0) {
    die("usage: build_shots.ts [--daemon rust-v0.1.N | --daemon <main commit> --built DIR]");
  } else {
    await main();
  }
}
