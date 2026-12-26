import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import os from "node:os";
import path from "node:path";
import { after, describe, it } from "node:test";
import {
  APK_CERT,
  DAEMON_TARGETS,
  type DaemonEntry,
  type DaemonFeed,
  publishApk,
  publishDaemon,
  stageApps,
  stageHomepage,
  stageDaemon,
} from "./build_shots.ts";

const tmpRoots: string[] = [];

function makeTmp(prefix: string): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tmpRoots.push(dir);
  return dir;
}

after(() => {
  for (const dir of tmpRoots) {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

function sha256Hex(content: string | Buffer): string {
  return createHash("sha256").update(content).digest("hex");
}

function makeTestGitRepo(tag: string, rustCommits: number): { repo: string; shortCommit: string } {
  const root = makeTmp("baude-site-git-");
  const origin = path.join(root, "origin.git");
  const repo = path.join(root, "work");
  const git = (cwd: string, ...args: string[]): string =>
    execFileSync("git", ["-C", cwd, ...args], {
      encoding: "utf8",
      env: {
        ...process.env,
        GIT_AUTHOR_NAME: "Test",
        GIT_AUTHOR_EMAIL: "test@example.com",
        GIT_COMMITTER_NAME: "Test",
        GIT_COMMITTER_EMAIL: "test@example.com",
      },
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();

  fs.mkdirSync(origin, { recursive: true });
  git(origin, "init", "--bare", "--initial-branch=main");
  execFileSync("git", ["clone", "--quiet", origin, repo], { stdio: "ignore" });
  git(repo, "checkout", "-q", "-B", "main");
  fs.mkdirSync(path.join(repo, "rust"), { recursive: true });
  for (let i = 1; i <= rustCommits; i++) {
    fs.writeFileSync(path.join(repo, "rust", "lib.rs"), `// commit ${i}\n`, "utf8");
    git(repo, "add", "rust/lib.rs");
    git(repo, "commit", "-q", "-m", `rust commit ${i}`);
  }
  git(repo, "tag", tag);
  git(repo, "push", "--quiet", "origin", "main", "--tags");
  const shortCommit = git(repo, "rev-parse", "--short", "HEAD");
  return { repo, shortCommit };
}

async function withServer(
  routes: Record<string, { status?: number; body: string | Record<string, unknown> }>,
  fn: (baseUrl: string) => Promise<void>,
): Promise<void> {
  const server = http.createServer((req, res) => {
    const hit = routes[req.url ?? "/"];
    if (!hit) {
      res.writeHead(404, { "Content-Type": "text/plain" });
      res.end("not found");
      return;
    }
    const status = hit.status ?? 200;
    if (typeof hit.body === "string") {
      res.writeHead(status, { "Content-Type": "text/plain" });
      res.end(hit.body);
    } else {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(hit.body));
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  try {
    await fn(`http://127.0.0.1:${port}`);
  } finally {
    await new Promise<void>((resolve, reject) => server.close((e) => (e ? reject(e) : resolve())));
  }
}

function releaseAssets(
  tag: string,
  version: string,
  baseUrl: string,
): {
  assets: Array<{ name: string; size: number; browser_download_url: string }>;
  shaRoutes: Record<string, { body: string }>;
  expectedSha: Map<string, string>;
  expectedSize: Map<string, number>;
} {
  const assets: Array<{ name: string; size: number; browser_download_url: string }> = [];
  const shaRoutes: Record<string, { body: string }> = {};
  const expectedSha = new Map<string, string>();
  const expectedSize = new Map<string, number>();

  DAEMON_TARGETS.forEach((target, idx) => {
    const file = `baude-daemon-${version}-${target}.tar.gz`;
    // Simulate >25 MiB daemon tarballs (over Cloudflare Workers' 25 MiB static asset limit)
    const size = 26_762_151 + idx * 500_000;
    const sha = sha256Hex(`${tag}-${target}`);
    expectedSha.set(target, sha);
    expectedSize.set(target, size);
    assets.push({
      name: file,
      size,
      browser_download_url: `https://github.com/nassir90/Baude/releases/download/${tag}/${file}`,
    });
    assets.push({
      name: `${file}.sha256`,
      size: 115,
      browser_download_url: `${baseUrl}/sums/${file}.sha256`,
    });
    // Mix uppercase hex to verify normalization to lowercase
    shaRoutes[`/sums/${file}.sha256`] = {
      body: `${idx === 0 ? sha.toUpperCase() : sha}  ${file}\n`,
    };
  });

  return { assets, shaRoutes, expectedSha, expectedSize };
}

describe("daemon site feed (GitHub Release URLs)", () => {
  it("stageDaemon writes GitHub Release URLs, drops stale local tarballs, and publishDaemon copies no tarballs", async () => {
    const tag = "rust-v0.1.126";
    const version = "0.1.126";
    const { repo, shortCommit } = makeTestGitRepo(tag, 3);
    const root = makeTmp("baude-site-stage-");
    const daemonDir = path.join(root, "baude-site-daemon");
    const outDir = path.join(root, "public");

    // Pre-populate daemonDir with an old tarball and old relative-path feed
    fs.mkdirSync(daemonDir, { recursive: true });
    fs.writeFileSync(path.join(daemonDir, "baude-daemon-0.1.123-aarch64-apple-darwin.tar.gz"), "stale-tarball");
    fs.writeFileSync(
      path.join(daemonDir, "baude-daemon.json"),
      JSON.stringify({
        daemons: [
          {
            target: "aarch64-apple-darwin",
            versionCode: 1,
            versionName: "old",
            file: "baude-daemon-0.1.123-aarch64-apple-darwin.tar.gz",
            size: 13,
            sha256: sha256Hex("stale-tarball"),
          },
        ],
      }),
    );

    // Pre-populate outDir with a stale daemon tarball and unrelated file
    fs.mkdirSync(outDir, { recursive: true });
    fs.writeFileSync(path.join(outDir, "baude-daemon-0.1.123-aarch64-apple-darwin.tar.gz"), "stale-out-tarball");
    fs.writeFileSync(path.join(outDir, "index.html"), "<html>ok</html>");

    const routes: Record<string, { status?: number; body: string | Record<string, unknown> }> = {};
    await withServer(routes, async (baseUrl) => {
      const { assets, shaRoutes, expectedSha, expectedSize } = releaseAssets(tag, version, baseUrl);
      routes[`/api/releases/tags/${tag}`] = { body: { tag_name: tag, assets } };
      Object.assign(routes, shaRoutes);
      routes["/live/baude-daemon.json"] = {
        body: { daemons: [{ target: "aarch64-apple-darwin", versionCode: 2 }] },
      };

      await stageDaemon(tag, {
        folder: daemonDir,
        live: `${baseUrl}/live/baude-daemon.json`,
        repo,
        api: `${baseUrl}/api/releases/tags`,
      });

      // Staged folder has only baude-daemon.json (old local tarballs wiped, new ones never downloaded)
      assert.deepEqual(fs.readdirSync(daemonDir), ["baude-daemon.json"]);

      const stagedFeed = JSON.parse(fs.readFileSync(path.join(daemonDir, "baude-daemon.json"), "utf8")) as DaemonFeed;
      assert.equal(stagedFeed.daemons.length, DAEMON_TARGETS.length);
      for (const entry of stagedFeed.daemons) {
        assert.equal(entry.versionCode, 3);
        assert.equal(entry.versionName, shortCommit);
        assert.equal(
          entry.file,
          `https://github.com/nassir90/Baude/releases/download/${tag}/baude-daemon-${version}-${entry.target}.tar.gz`,
        );
        assert.equal(entry.size, expectedSize.get(entry.target));
        assert.equal(entry.sha256, expectedSha.get(entry.target));
      }

      // Publish onto outDir
      const published = await publishDaemon(daemonDir, outDir, `${baseUrl}/live/baude-daemon.json`);
      assert.ok(published);
      assert.deepEqual(published, stagedFeed);

      // Stale tarballs removed, no new tarballs copied, unrelated files preserved
      assert.deepEqual(fs.readdirSync(outDir).sort(), ["baude-daemon.json", "index.html"]);
      const outFeed = JSON.parse(fs.readFileSync(path.join(outDir, "baude-daemon.json"), "utf8")) as DaemonFeed;
      assert.deepEqual(outFeed, stagedFeed);
    });
  });

  it("stageDaemon rejects versionCode below live feed and leaves existing folder untouched", async () => {
    const tag = "rust-v0.1.126";
    const { repo } = makeTestGitRepo(tag, 2);
    const root = makeTmp("baude-site-mono-");
    const daemonDir = path.join(root, "baude-site-daemon");
    fs.mkdirSync(daemonDir, { recursive: true });
    fs.writeFileSync(path.join(daemonDir, "marker.txt"), "keep");

    const routes: Record<string, { body: Record<string, unknown> }> = {
      "/live/baude-daemon.json": {
        body: { daemons: [{ target: "aarch64-apple-darwin", versionCode: 99 }] },
      },
    };
    await withServer(routes, async (baseUrl) => {
      await assert.rejects(
        () =>
          stageDaemon(tag, {
            folder: daemonDir,
            live: `${baseUrl}/live/baude-daemon.json`,
            repo,
            api: `${baseUrl}/api/releases/tags`,
          }),
        /below the live one's, 99/,
      );
      assert.equal(fs.readFileSync(path.join(daemonDir, "marker.txt"), "utf8"), "keep");
    });
  });

  it("stageDaemon rejects missing asset, missing sha256 sidecar, bad sha256, or non-https URL", async () => {
    const tag = "rust-v0.1.126";
    const version = "0.1.126";
    const { repo } = makeTestGitRepo(tag, 1);
    const root = makeTmp("baude-site-err-");
    const daemonDir = path.join(root, "baude-site-daemon");

    const routes: Record<string, { status?: number; body: string | Record<string, unknown> }> = {};
    await withServer(routes, async (baseUrl) => {
      // 1. Missing tarball asset
      routes[`/api/releases/tags/${tag}`] = { body: { assets: [] } };
      await assert.rejects(
        () => stageDaemon(tag, { folder: daemonDir, live: null, repo, api: `${baseUrl}/api/releases/tags` }),
        /missing baude-daemon-0\.1\.126-aarch64-apple-darwin\.tar\.gz/,
      );

      // 2. Missing .sha256 sidecar
      const { assets, shaRoutes } = releaseAssets(tag, version, baseUrl);
      routes[`/api/releases/tags/${tag}`] = {
        body: { assets: assets.filter((a) => !a.name.endsWith(".sha256")) },
      };
      await assert.rejects(
        () => stageDaemon(tag, { folder: daemonDir, live: null, repo, api: `${baseUrl}/api/releases/tags` }),
        /missing baude-daemon-0\.1\.126-aarch64-apple-darwin\.tar\.gz\.sha256/,
      );

      // 3. Invalid .sha256 content
      routes[`/api/releases/tags/${tag}`] = { body: { assets } };
      Object.assign(routes, shaRoutes);
      routes[`/sums/baude-daemon-${version}-aarch64-apple-darwin.tar.gz.sha256`] = { body: "not-a-hash\n" };
      await assert.rejects(
        () => stageDaemon(tag, { folder: daemonDir, live: null, repo, api: `${baseUrl}/api/releases/tags` }),
        /not a sha256/,
      );

      // 4. Non-HTTPS asset download URL
      const httpAssets = assets.map((a, idx) =>
        idx === 0 ? { ...a, browser_download_url: a.browser_download_url.replace("https://", "http://") } : a,
      );
      routes[`/api/releases/tags/${tag}`] = { body: { assets: httpAssets } };
      await assert.rejects(
        () => stageDaemon(tag, { folder: daemonDir, live: null, repo, api: `${baseUrl}/api/releases/tags` }),
        /invalid release metadata/,
      );
    });
  });

  it("a target the release hasn't got yet is taken from the newest one that has it, never older than the live one", async () => {
    const { repo } = makeTestGitRepo("rust-v0.1.125", 2);
    const git = (...args: string[]) => execFileSync("git", ["-C", repo, "-c", "user.name=T", "-c", "user.email=t@example.com", ...args], { stdio: "ignore" });
    fs.writeFileSync(path.join(repo, "rust", "lib.rs"), "// newer\n");
    git("commit", "-qam", "newer");
    git("tag", "rust-v0.1.126");
    git("push", "-q", "origin", "main", "--tags");
    const daemonDir = path.join(makeTmp("baude-site-mixed-"), "daemon");
    const routes: Record<string, { body: string | Record<string, unknown> }> = {};
    await withServer(routes, async (baseUrl) => {
      const before = releaseAssets("rust-v0.1.125", "0.1.125", baseUrl);
      const now = releaseAssets("rust-v0.1.126", "0.1.126", baseUrl);
      Object.assign(routes, before.shaRoutes, now.shaRoutes);
      // (0.1.126 has no Intel Mac package, and Linux arm64's has no checksum yet)
      const got = now.assets.filter((a) => !a.name.includes("x86_64-apple-darwin") && a.name !== "baude-daemon-0.1.126-aarch64-unknown-linux-gnu.tar.gz.sha256");
      const release = { tag_name: "rust-v0.1.126", assets: got };
      routes["/api/releases/tags/rust-v0.1.126"] = { body: release };
      routes["/api/releases?per_page=100"] = {
        body: [{ tag_name: "rust-v0.1.127", assets: [] }, { tag_name: "rust-v0.1.125", assets: before.assets }, release] as unknown as Record<string, unknown>,
      };
      const kept = { target: "aarch64-unknown-linux-gnu", versionCode: 3, versionName: "live", file: "https://example.com/live.tar.gz", size: 1, sha256: "b".repeat(64) };
      routes["/live.json"] = { body: { daemons: [kept, { ...kept, target: "x86_64-apple-darwin", versionCode: 1 }] } };
      await stageDaemon("rust-v0.1.126", { folder: daemonDir, live: `${baseUrl}/live.json`, repo, api: `${baseUrl}/api/releases/tags` });
      const { daemons } = JSON.parse(fs.readFileSync(path.join(daemonDir, "baude-daemon.json"), "utf8")) as DaemonFeed;
      const by = new Map(daemons.map((d) => [d.target, d]));
      assert.equal(by.get("aarch64-apple-darwin")?.versionCode, 3);
      assert.match(by.get("aarch64-apple-darwin")?.file ?? "", /0\.1\.126/);
      assert.equal(by.get("x86_64-apple-darwin")?.versionCode, 2);
      assert.match(by.get("x86_64-apple-darwin")?.file ?? "", /0\.1\.125/);
      assert.deepEqual(by.get("aarch64-unknown-linux-gnu"), kept);
    });
  });

  it("stageApps takes each target from the newest release that has it", async () => {
    const folder = makeTmp("baude-site-apps-");
    const routes: Record<string, { body: string | Record<string, unknown> }> = {};
    await withServer(routes, async (baseUrl) => {
      const app = (n: number, target: string, ext: string) => {
        const name = `baude-gpui-0.1.${n}-${target}.${ext}`;
        routes[`/sums/${name}`] = { body: `${sha256Hex(name)}  ${name}\n` };
        return [
          { name, size: 5, browser_download_url: `https://example.com/${name}` },
          { name: `${name}.sha256`, size: 1, browser_download_url: `${baseUrl}/sums/${name}` },
        ];
      };
      const mac = "aarch64-apple-darwin", intel = "x86_64-apple-darwin", linux = "x86_64-unknown-linux-gnu";
      const newest = { tag_name: "rust-v0.1.9", assets: app(9, mac, "zip") };
      routes["/api/releases/tags/rust-v0.1.9"] = { body: newest };
      routes["/api/releases?per_page=100"] = {
        body: [
          { tag_name: "rust-v0.1.7", assets: [...app(7, mac, "zip"), ...app(7, intel, "zip"), ...app(7, linux, "tar.gz")] },
          newest,
          { tag_name: "rust-v0.1.8", assets: app(8, linux, "tar.gz") },
        ] as unknown as Record<string, unknown>,
      };
      assert.equal(await stageApps("rust-v0.1.9", folder, `${baseUrl}/api/releases/tags`, null), 3);
      const { apps } = JSON.parse(fs.readFileSync(path.join(folder, "baude-apps.json"), "utf8")) as { apps: { target: string; versionName: string; versionCode: number }[] };
      assert.deepEqual(apps.map((a) => [a.target, a.versionName, a.versionCode]), [[mac, "0.1.9", 1009], [intel, "0.1.7", 1007], [linux, "0.1.8", 1008]]);

      // (GitHub's list not read: the live feed stands for what the release lacks. Its placeholder isn't news, and a package
      // that isn't what its .sha256 says isn't there)
      delete routes["/api/releases?per_page=100"];
      const live = { app: "gpui", target: linux, versionCode: 1006, versionName: "0.1.6", file: "https://example.com/6.tar.gz", size: 1, sha256: "c".repeat(64) };
      routes["/live.json"] = { body: { apps: [live, { ...live, target: mac, versionCode: 3 }] } };
      const bad = app(9, intel, "zip").map((a) => ({ ...a, digest: `sha256:${"d".repeat(64)}` }));
      routes["/api/releases/tags/rust-v0.1.9"] = { body: { ...newest, assets: [...newest.assets, ...bad], body: "Its packages are added as each is built." } };
      assert.equal(await stageApps("rust-v0.1.9", folder, `${baseUrl}/api/releases/tags`, `${baseUrl}/live.json`), 2);
      const again = (JSON.parse(fs.readFileSync(path.join(folder, "baude-apps.json"), "utf8")) as { apps: { target: string; versionCode: number; notes?: string }[] }).apps;
      assert.deepEqual(again.map((a) => [a.target, a.versionCode]), [[mac, 1009], [linux, 1006]]);
      assert.doesNotMatch(again[0].notes ?? "", /as each is built/);
    });
  });

  it("publishDaemon enforces live monotonicity and rejects insecure http:// URLs or empty feeds", async () => {
    const root = makeTmp("baude-site-pub-");
    const daemonDir = path.join(root, "daemon");
    const outDir = path.join(root, "out");
    fs.mkdirSync(daemonDir, { recursive: true });
    fs.mkdirSync(outDir, { recursive: true });

    const validEntry: DaemonEntry = {
      target: "aarch64-apple-darwin",
      versionCode: 10,
      versionName: "abc1234",
      file: "https://github.com/nassir90/Baude/releases/download/rust-v0.1.126/baude-daemon-0.1.126-aarch64-apple-darwin.tar.gz",
      size: 26_762_151,
      sha256: "a".repeat(64),
    };

    // Monotonicity check
    fs.writeFileSync(path.join(daemonDir, "baude-daemon.json"), JSON.stringify({ daemons: [validEntry] }));
    await withServer(
      { "/live/baude-daemon.json": { body: { daemons: [{ target: "aarch64-apple-darwin", versionCode: 11 }] } } },
      async (baseUrl) => {
        await assert.rejects(
          () => publishDaemon(daemonDir, outDir, `${baseUrl}/live/baude-daemon.json`),
          /below the live one's, 11/,
        );
      },
    );

    // (each target's own version, not only the highest: none goes back, and none goes)
    const linux = "x86_64-unknown-linux-gnu";
    for (const [staged, why] of [
      [[validEntry, { ...validEntry, target: linux, versionCode: 7 }], /x86_64-unknown-linux-gnu's versionCode 7 is below the live one's, 9/],
      [[validEntry], /has none for x86_64-unknown-linux-gnu/],
    ] as const) {
      fs.writeFileSync(path.join(daemonDir, "baude-daemon.json"), JSON.stringify({ daemons: staged }));
      await withServer({ "/live.json": { body: { daemons: [validEntry, { ...validEntry, target: linux, versionCode: 9 }] } } }, async (baseUrl) => {
        await assert.rejects(() => publishDaemon(daemonDir, outDir, `${baseUrl}/live.json`), why);
      });
    }

    // Insecure http:// URL rejected
    fs.writeFileSync(
      path.join(daemonDir, "baude-daemon.json"),
      JSON.stringify({
        daemons: [{ ...validEntry, file: validEntry.file.replace("https://", "http://") }],
      }),
    );
    await assert.rejects(() => publishDaemon(daemonDir, outDir, null), /must use https:\/\//);

    // Empty daemons list rejected
    fs.writeFileSync(path.join(daemonDir, "baude-daemon.json"), JSON.stringify({ daemons: [] }));
    await assert.rejects(() => publishDaemon(daemonDir, outDir, null), /has no daemon entries/);
  });

  it("stageDaemon --built DIR and publishDaemon continue to support local tarballs", async () => {
    const tag = "rust-v0.1.126";
    const { repo } = makeTestGitRepo(tag, 2);
    const root = makeTmp("baude-site-built-");
    const builtDir = path.join(root, "built");
    const daemonDir = path.join(root, "daemon");
    const outDir = path.join(root, "out");
    fs.mkdirSync(builtDir, { recursive: true });
    fs.mkdirSync(outDir, { recursive: true });

    const tarName = "baude-daemon-0.1.126-aarch64-apple-darwin.tar.gz";
    const tarBytes = Buffer.from("fake-local-tarball-bytes");
    fs.writeFileSync(path.join(builtDir, tarName), tarBytes);

    await stageDaemon(tag, { folder: daemonDir, live: null, repo, built: builtDir });
    const published = await publishDaemon(daemonDir, outDir, null);
    assert.ok(published);
    assert.equal(published.daemons.length, 1);
    assert.equal(published.daemons[0].file, tarName);
    assert.equal(published.daemons[0].size, tarBytes.length);
    assert.equal(published.daemons[0].sha256, sha256Hex(tarBytes));
    assert.deepEqual(fs.readdirSync(outDir).sort(), [tarName, "baude-daemon.json"]);
  });
});

describe("publishApk", () => {
  function built(): { apk: string; out: string } {
    const dir = makeTmp("baude-site-apk-");
    const apk = path.join(dir, "app-release.apk");
    fs.writeFileSync(apk, "an app");
    const meta = { elements: [{ versionCode: 7, versionName: "0123abcde" }] };
    fs.writeFileSync(path.join(dir, "output-metadata.json"), JSON.stringify(meta));
    return { apk, out: makeTmp("baude-site-out-") };
  }

  it("publishes an app signed as the phones' are", async () => {
    const { apk, out } = built();
    await publishApk(apk, out, null, () => APK_CERT);
    const feed = JSON.parse(fs.readFileSync(path.join(out, "baude-android.json"), "utf8"));
    assert.equal(feed.versionCode, 7);
    assert.equal(feed.sha256, sha256Hex("an app"));
  });

  it("publishes nothing signed with another certificate", async () => {
    const { apk, out } = built();
    await assert.rejects(publishApk(apk, out, null, () => "ab".repeat(32)), /no phone that has it could update/);
    assert.deepEqual(fs.readdirSync(out), []);
  });

  it("publishes nothing whose certificate can't be read", async () => {
    const { apk, out } = built(); // (not an APK: apksigner, if there is one, says so)
    await assert.rejects(publishApk(apk, out, null), /not publishing the Android app/);
    assert.deepEqual(fs.readdirSync(out), []);
  });
});

it("stages the homepage with local assets without changing the app feeds", () => {
  const out = makeTmp("baude-homepage-");
  const feed = path.join(out, "baude-apps.json");
  fs.writeFileSync(feed, "existing");
  stageHomepage(out);
  const html = fs.readFileSync(path.join(out, "index.html"), "utf8");
  for (const [, url] of html.matchAll(/(?:src|href)="([^"#]+)"/g)) {
    if (!url.startsWith("https://")) assert.ok(fs.existsSync(path.join(out, url)), url);
  }
  assert.equal(fs.readFileSync(feed, "utf8"), "existing");
});
