import assert from "node:assert/strict";
import test from "node:test";
import { BuildRateLimiter, buildableLists, legacyBuildableLists, buildKey, handle, readMods, readNativeMods, WORKFLOW } from "./worker.js";

const CATALOG_REPO = "someone/horizon";
const CATALOG_REF = "debug/force-build-user-mods-20261207"
const BUILD_REPO = "someone/rlmlauncher";
const BUILD_REF = "debug/force-build-user-mods-20261207"
const TAG = "v1.1.0-shared-worlds-mods";
const DEVICE = "0123456789abcdef0123456789abcdef";
const NOW = Date.parse("2026-11-24T12:00:00Z");

function durableLimiter() {
  const map = new Map();
  let tail = Promise.resolve();
  const storage = {
    async get(key) { return map.get(key); },
    async put(key, value) { map.set(key, value); },
    async delete(key) {
      if (Array.isArray(key)) { for (const item of key) map.delete(item); return key.length; }
      return map.delete(key);
    },
    async list() { return new Map(map); },
    async setAlarm() {},
    transaction(fn) {
      const next = tail.then(() => fn(storage));
      tail = next.catch(() => {});
      return next;
    },
  };
  const object = new BuildRateLimiter({ storage });
  return {
    map,
    idFromName() { return "global"; },
    get() { return { fetch: (url, init) => object.fetch(new Request(url, init)) }; },
  };
}

function github({ buildable = { waymap: "1.2.0", appleskin: "3.0.1" }, legacy = [], artifacts = [], runs = [], runDetails = {}, jobs = {}, dispatch = 204, stop = 202, rerun = 201 } = {}) {
  const calls = [];
  const fetcher = async (url, init = {}) => {
    const parsed = new URL(url);
    if (parsed.hostname === "raw.githubusercontent.com") {
      calls.push({ kind: "catalog", url, init });
      if (parsed.pathname === `/${CATALOG_REPO}/${CATALOG_REF}/packaging/ios/catalog-buildable.json`) {
        return buildable === null ? new Response("missing", { status: 404 }) : Response.json({ mods: buildable });
      }
      if (parsed.pathname === `/${CATALOG_REPO}/${CATALOG_REF}/packaging/ios/registry/older.json`) {
        return legacy === null ? new Response("missing", { status: 404 }) : Response.json({ projects: legacy });
      }
      return new Response("missing", { status: 404 });
    }
    calls.push({ kind: "github", url, init });
    assert.equal(parsed.hostname, "api.github.com");
    assert.equal(init.headers.authorization, "Bearer token");
    assert.ok(parsed.pathname.startsWith(`/repos/${BUILD_REPO}/`), `unexpected GitHub repository: ${parsed.pathname}`);
    const base = `/repos/${BUILD_REPO}/actions`;
    if (parsed.pathname === `${base}/artifacts`) {
      const name = parsed.searchParams.get("name");
      const page = Number(parsed.searchParams.get("page") ?? 1);
      const matching = artifacts.filter((a) => a.name === name);
      return Response.json({ artifacts: matching.slice((page - 1) * 100, page * 100) });
    }
    if (parsed.pathname === `${base}/workflows/${WORKFLOW}/dispatches`) return new Response(null, { status: dispatch });
    if (parsed.pathname === `${base}/workflows/${WORKFLOW}/runs`) {
      const page = Number(parsed.searchParams.get("page") ?? 1);
      return Response.json({ workflow_runs: runs.slice((page - 1) * 100, page * 100) });
    }
    const runDetail = /\/actions\/runs\/(\d+)$/.exec(parsed.pathname);
    if (runDetail) return runDetails[runDetail[1]] ? Response.json(runDetails[runDetail[1]]) : new Response("missing", { status: 404 });
    const jobMatch = /\/runs\/(\d+)\/jobs$/.exec(parsed.pathname);
    if (jobMatch) return Response.json({ jobs: jobs[jobMatch[1]] ?? [] });
    const zipMatch = /\/artifacts\/(\d+)\/zip$/.exec(parsed.pathname);
    if (zipMatch) return new Response(null, { status: 302, headers: { location: `https://files.example/${zipMatch[1]}?sig=short` } });
    if (/\/runs\/\d+\/cancel$/.test(parsed.pathname)) return new Response(null, { status: stop });
    if (/\/runs\/\d+\/rerun-failed-jobs$/.test(parsed.pathname)) return new Response(null, { status: rerun });
    return new Response("not found", { status: 404 });
  };
  return { fetcher, calls };
}

const env = (more = {}) => {
  buildableLists.clear();
  legacyBuildableLists.clear();
  return { REPO: CATALOG_REPO, CATALOG_REF, BUILD_REPO, BUILD_REF, GITHUB_TOKEN: "token", RATE_LIMITER: durableLimiter(), ...more };
};
const post = (body) => new Request("https://builds.example/v1/build", { method: "POST", body: JSON.stringify(body) });
const get = (path) => new Request(`https://builds.example${path}`);
const asking = (mods = ["waymap@1.2.0", "appleskin@3.0.1"], more = {}) => post({ tag: TAG, mods, device: DEVICE, ...more });
const MODS = ["appleskin@3.0.1", "waymap@1.2.0"];
const LEGACY = [{
  id: "simple_voice_chat",
  kind: "native-mod",
  versions: [{
    version: "1.0.1",
    game: "26.3",
    file: {
      name: "simple_voice_chat-1.0.1.hnmod",
      url: "https://github.com/example/voice/releases/download/v1.0.1/simple_voice_chat-1.0.1.hnmod",
      size: 1234,
      sha256: "a".repeat(64),
    },
  }],
}];
const posts = (calls) => calls.filter((c) => c.kind === "github" && c.init.method === "POST");

test("canonicalizes mod order and hashes tag plus sorted versions", async () => {
  const a = readMods(["waymap@1.2.0", "appleskin@3.0.1"], 24).mods;
  const b = readMods(["appleskin@3.0.1", "waymap@1.2.0"], 24).mods;
  assert.deepEqual(a, MODS);
  assert.deepEqual(a, b);
  assert.equal(await buildKey(TAG, a), await buildKey(TAG, b));
  assert.match(await buildKey(TAG, a), /^[0-9a-f]{24}$/);
  assert.notEqual(await buildKey(TAG, a), await buildKey("v1.1.0", a));
  const legacy = readNativeMods(["simple_voice_chat@1.0.1"], 24).mods;
  assert.notEqual(await buildKey(TAG, a), await buildKey(TAG, a, legacy));
  assert.equal(await buildKey(TAG, a, legacy), await buildKey(TAG, a, [...legacy]));
});

test("validates exact legacy native mod ids and versions", () => {
  assert.deepEqual(readNativeMods(["simple_voice_chat@1.0.1"], 24).mods, ["simple_voice_chat@1.0.1"]);
  assert.deepEqual(readNativeMods(["old-mod@0.2.0"], 24).mods, ["old-mod@0.2.0"]);
  for (const mods of ["simple_voice_chat@1.0.1", ["Simple@1"], ["voice"], ["voice@1", "voice@2"]]) {
    assert.ok(readNativeMods(mods, 24).error);
  }
});

test("rejects invalid requests before dispatching a build", async () => {
  const { fetcher, calls } = github();
  const e = env();
  for (const mods of [[], "waymap@1", ["waymap"], ["Waymap@1.0"], ["waymap@1", "waymap@2"], Array.from({ length: 25 }, (_, i) => `mod${i}@1`)]) {
    const response = await handle(asking(mods), e, fetcher, NOW);
    assert.equal(response.status, 400);
  }
  assert.equal(posts(calls).length, 0);
});

test("catalog metadata comes from Horizon while dispatch targets RLMLauncher on its configured branch", async () => {
  const { fetcher, calls } = github();
  const e = env();
  const response = await handle(asking(), e, fetcher, NOW);
  assert.equal(response.status, 202);
  const { key, state } = await response.json();
  assert.equal(state, "queued");
  const catalog = calls.find((c) => c.kind === "catalog");
  assert.ok(catalog.url.includes(`/${CATALOG_REPO}/${CATALOG_REF}/packaging/ios/catalog-buildable.json`));
  const dispatch = posts(calls)[0];
  assert.ok(dispatch.url.includes(`/repos/${BUILD_REPO}/actions/workflows/${WORKFLOW}/dispatches`));
  assert.deepEqual(JSON.parse(dispatch.init.body), { ref: BUILD_REF, inputs: { mods: MODS.join(","), key } });
  assert.equal(e.RATE_LIMITER.map.get(`d:2026-11-24:${DEVICE}`).count, 1);
  const duplicate = await handle(asking([...MODS].reverse()), e, fetcher, NOW + 5000);
  assert.deepEqual(await duplicate.json(), { key, state: "queued" });
  assert.equal(posts(calls).length, 1);
});

test("legacy-only builds validate the archived registry and dispatch exact native_mods", async () => {
  const { fetcher, calls } = github({ legacy: LEGACY });
  const e = env();
  const response = await handle(asking([], { native_mods: ["simple_voice_chat@1.0.1"] }), e, fetcher, NOW);
  assert.equal(response.status, 202);
  const { key, state } = await response.json();
  assert.equal(state, "queued");
  const dispatch = posts(calls)[0];
  assert.deepEqual(JSON.parse(dispatch.init.body), {
    ref: BUILD_REF,
    inputs: { mods: "", native_mods: "simple_voice_chat@1.0.1", key },
  });
  assert.ok(calls.some((c) => c.kind === "catalog" && c.url.endsWith("/packaging/ios/registry/older.json")));
});

test("legacy-only builds reject ids and versions absent from the verified registry", async () => {
  const { fetcher, calls } = github({ legacy: LEGACY });
  const e = env();
  for (const native_mods of [["simple_voice_chat@9.9.9"], ["not_listed@1.0.0"]]) {
    const response = await handle(asking([], { native_mods }), e, fetcher, NOW);
    assert.equal(response.status, 400);
  }
  assert.equal(posts(calls).length, 0);
});

test("a valid but empty older-format registry refuses every legacy package", async () => {
  const { fetcher, calls } = github({ legacy: [] });
  const e = env();
  const response = await handle(asking([], { native_mods: ["simple_voice_chat@1.0.1"] }), e, fetcher, NOW);
  assert.equal(response.status, 400);
  assert.match((await response.json()).error, /isn't in the verified older-format registry/i);
  assert.equal(posts(calls).length, 0);
});

test("legacy-only builds fail closed when the verified registry cannot be fetched", async () => {
  const { fetcher, calls } = github({ legacy: null });
  const e = env();
  const response = await handle(asking([], { native_mods: ["simple_voice_chat@1.0.1"] }), e, fetcher, NOW);
  assert.equal(response.status, 503);
  assert.match((await response.json()).error, /registry is unavailable/i);
  assert.equal(posts(calls).length, 0);
});

test("mixed catalog and legacy builds dispatch both exact package lists", async () => {
  const { fetcher, calls } = github({ legacy: LEGACY });
  const e = env();
  const response = await handle(asking(MODS, { native_mods: ["simple_voice_chat@1.0.1"] }), e, fetcher, NOW);
  assert.equal(response.status, 202);
  const dispatch = posts(calls)[0];
  const sent = JSON.parse(dispatch.init.body);
  assert.deepEqual(sent.inputs, {
    mods: MODS.join(","),
    native_mods: "simple_voice_chat@1.0.1",
    key: sent.inputs.key,
  });
  assert.match(sent.inputs.key, /^[0-9a-f]{24}$/);
});

test("simultaneous identical app requests dispatch exactly one GitHub workflow", async () => {
  const { fetcher, calls } = github();
  const e = env();
  const [a, b] = await Promise.all([
    handle(asking(), e, fetcher, NOW),
    handle(asking([...MODS].reverse()), e, fetcher, NOW),
  ]);
  assert.ok([200, 202].includes(a.status));
  assert.ok([200, 202].includes(b.status));
  assert.equal(posts(calls).length, 1);
  assert.equal(e.RATE_LIMITER.map.get(`d:2026-11-24:${DEVICE}`).count, 1);
});

test("requires explicit build repository and ref configuration", async () => {
  const { fetcher } = github();
  for (const config of [
    { CATALOG_REF: undefined },
    { BUILD_REPO: undefined },
    { BUILD_REF: undefined },
    { BUILD_REPO: "not a repo" },
    { BUILD_REF: "../main" },
    { RATE_LIMITER: undefined },
  ]) {
    const response = await handle(asking(), env(config), fetcher, NOW);
    assert.equal(response.status, 503);
  }
});

test("reports a missing workflow/ref separately from GitHub service failures", async () => {
  const missing = github({ dispatch: 422 });
  const unavailable = await handle(asking(), env(), missing.fetcher, NOW);
  assert.equal(unavailable.status, 400);
  assert.match((await unavailable.json()).error, /workflow is unavailable/);

  const down = github({ dispatch: 500 });
  const failed = await handle(asking(), env(), down.fetcher, NOW);
  assert.equal(failed.status, 502);
  assert.match((await failed.json()).error, /GitHub did not start the build \(500\)/);
});

test("refuses catalog mods that the engine says cannot be embedded", async () => {
  const { fetcher, calls } = github();
  const response = await handle(asking(["voice_chat@1.0.3"]), env(), fetcher, NOW);
  assert.equal(response.status, 400);
  assert.match((await response.json()).error, /voice_chat can't be built/);
  assert.equal(posts(calls).length, 0);
});

test("polls runs and artifacts only in RLMLauncher, then redirects to GitHub's artifact URL", async () => {
  const key = await buildKey(TAG, MODS);
  const running = github({ runs: [{ id: 8, display_title: `mod-build ${key}`, status: "in_progress", run_started_at: "2026-11-24T11:50:00Z", created_at: "2026-11-24T11:49:00Z" }] });
  const during = await handle(asking(), env(), running.fetcher, NOW);
  assert.deepEqual(await during.json(), { key, state: "building", since: "2026-11-24T11:50:00Z" });
  assert.ok(running.calls.every((c) => c.kind !== "github" || c.url.includes(`/repos/${BUILD_REPO}/`)));

  const done = github({ artifacts: [
    { id: 41, name: `mod-build-${key}`, expired: true, created_at: "2026-11-01T00:00:00Z" },
    { id: 42, name: `mod-build-${key}`, expired: false, created_at: "2026-11-24T11:58:00Z", size_in_bytes: 123456, expires_at: "2026-12-01T11:58:00Z", workflow_run: { id: 99, head_branch: BUILD_REF, head_repository_id: 7, repository_id: 7 } },
  ], runDetails: { 99: { display_title: `mod-build ${key}`, path: `.github/workflows/${WORKFLOW}`, event: "workflow_dispatch", status: "completed", conclusion: "success", head_branch: BUILD_REF } } });
  const ready = await handle(asking(), env(), done.fetcher, NOW);
  assert.deepEqual(await ready.json(), { key, state: "ready", size: 123456, expires: "2026-12-01T11:58:00Z" });
  const link = await handle(get(`/v1/build/${key}/ipa`), env(), done.fetcher, NOW);
  assert.equal(link.status, 302);
  assert.equal(link.headers.get("location"), "https://files.example/42?sig=short");
});

test("paginates GitHub workflow runs instead of missing older queued builds", async () => {
  const key = await buildKey(TAG, MODS);
  const recent = Array.from({ length: 100 }, (_, i) => ({
    id: 1000 + i, display_title: `other build ${i}`, status: "completed",
    created_at: "2026-11-24T11:59:00Z",
  }));
  const target = { id: 77, display_title: `mod-build ${key}`, status: "in_progress", created_at: "2026-11-24T11:40:00Z", run_started_at: "2026-11-24T11:41:00Z" };
  const { fetcher, calls } = github({ runs: [...recent, target] });
  const response = await handle(get(`/v1/build/${key}`), env(), fetcher, NOW);
  assert.deepEqual(await response.json(), { key, state: "building", since: "2026-11-24T11:41:00Z" });
  assert.ok(calls.some((c) => c.url.includes("page=2")));
});

test("does not hand out a same-named artifact from another branch or workflow run", async () => {
  const key = await buildKey(TAG, MODS);
  const { fetcher } = github({ artifacts: [
    { id: 12, name: `mod-build-${key}`, expired: false, created_at: "2026-11-24T11:58:00Z", size_in_bytes: 1234, workflow_run: { id: 88, head_branch: "main", head_repository_id: 7, repository_id: 7 } },
  ] });
  const response = await handle(get(`/v1/build/${key}/ipa`), env(), fetcher, NOW);
  assert.equal(response.status, 404);
});

test("reports the failing workflow step and holds retries for an hour", async () => {
  const key = await buildKey(TAG, MODS);
  const { fetcher } = github({
    runs: [{ id: 9, display_title: `mod-build ${key}`, status: "completed", conclusion: "failure", updated_at: "2026-11-24T11:40:00Z" }],
    jobs: { 9: [{ conclusion: "failure", steps: [{ name: "Compile Horizon", conclusion: "failure" }] }] },
  });
  const response = await handle(asking(), env(), fetcher, NOW);
  assert.deepEqual(await response.json(), { key, state: "failed", since: "2026-11-24T11:40:00Z", reason: "The build failed at: Compile Horizon." });
});

test("a failed build can be retried after the one-hour hold without bypassing daily counts", async () => {
  const key = await buildKey(TAG, MODS);
  const e = env();
  const stub = e.RATE_LIMITER.get("global");
  await stub.fetch("https://rate-limiter/reserve", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device: DEVICE, day: "2026-11-24", perDevice: 6, perDay: 300, now: NOW - 2 * 60 * 60 * 1000 }),
  });
  const { fetcher, calls } = github({ runs: [{ id: 31, display_title: `mod-build ${key}`, status: "completed", conclusion: "failure", updated_at: "2026-11-24T11:00:00Z" }] });
  const response = await handle(asking(), e, fetcher, NOW);
  assert.equal(response.status, 202);
  assert.equal(posts(calls).length, 1);
  assert.equal(e.RATE_LIMITER.map.get(`d:2026-11-24:${DEVICE}`).count, 2);
});

test("retries a run that GitHub never assigned a machine to, at most three attempts", async () => {
  const key = await buildKey(TAG, MODS);
  const { fetcher, calls } = github({
    runs: [{ id: 9, display_title: `mod-build ${key}`, status: "completed", conclusion: "failure", run_attempt: 1, updated_at: "2026-11-24T11:40:00Z" }],
    jobs: { 9: [{ conclusion: "cancelled", steps: [] }] },
  });
  const e = env();
  const response = await handle(get(`/v1/build/${key}`), e, fetcher, NOW);
  assert.deepEqual(await response.json(), { key, state: "queued" });
  assert.equal(calls.filter((c) => c.url.endsWith("/rerun-failed-jobs")).length, 1);
});

test("cancellation is limited to the requesting device and only its unshared build", async () => {
  const key = await buildKey(TAG, MODS);
  const e = env();
  const { fetcher, calls } = github({ runs: [{ id: 77, display_title: `mod-build ${key}`, status: "in_progress", created_at: "2026-11-24T11:50:00Z" }] });
  const reservation = await e.RATE_LIMITER.get("global").fetch("https://rate-limiter/reserve", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device: DEVICE, day: "2026-11-24", perDevice: 6, perDay: 300, now: NOW }),
  });
  assert.equal((await reservation.json()).allowed, true);
  const response = await handle(new Request(`https://builds.example/v1/build/${key}/cancel`, { method: "POST", body: JSON.stringify({ device: DEVICE }) }), e, fetcher, NOW);
  const body = await response.json();
  assert.equal(response.status, 200, JSON.stringify(body));
  assert.equal(body.stopped, true);
  assert.equal(calls.filter((c) => c.url.endsWith("/cancel")).length, 1);
  const claim = await (await e.RATE_LIMITER.get("global").fetch(`https://rate-limiter/status?key=${key}`)).json();
  assert.equal(claim.cancelledRunId, "77");

  const completed = github({ runs: [{ id: 77, display_title: `mod-build ${key}`, status: "completed", conclusion: "cancelled", created_at: "2026-11-24T11:50:00Z", updated_at: "2026-11-24T11:55:00Z" }] });
  const state = await handle(get(`/v1/build/${key}`), e, completed.fetcher, NOW);
  assert.deepEqual(await state.json(), { key, state: "none" });
  const rebuilt = await handle(asking(), e, completed.fetcher, NOW + 1000);
  assert.equal(rebuilt.status, 202);
  assert.equal(posts(completed.calls).length, 1);
});

test("Durable Object reservations atomically enforce daily limits and deduplicate concurrent builds", async () => {
  const binding = durableLimiter();
  const stub = binding.get("global");
  const reserve = (key, device) => stub.fetch("https://rate-limiter/reserve", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device, day: "2026-11-24", perDevice: 1, perDay: 2, now: NOW }),
  });
  const keyA = "a".repeat(24);
  const keyB = "b".repeat(24);
  const [first, duplicate] = await Promise.all([reserve(keyA, DEVICE), reserve(keyA, DEVICE)]);
  const results = [await first.json(), await duplicate.json()];
  assert.equal(results.filter((x) => !x.duplicate).length, 1);
  assert.equal(results.filter((x) => x.duplicate).length, 1);
  assert.equal(binding.map.get(`d:2026-11-24:${DEVICE}`).count, 1);
  const shared = await reserve(keyA, "f".repeat(32));
  assert.equal((await shared.json()).shared, true);
  const claim = await (await stub.fetch(`https://rate-limiter/status?key=${keyA}`)).json();
  assert.equal(claim.shared, true);
  assert.equal((await reserve(keyB, "e".repeat(32))).status, 200);
  const over = await reserve("c".repeat(24), "d".repeat(32));
  assert.equal((await over.json()).allowed, false);
});

test("enforces per-device and global daily limits", async () => {
  const { fetcher } = github();
  const e = env({ PER_DEVICE_PER_DAY: "1", PER_DAY: "2" });
  assert.equal((await handle(asking(["waymap@1"]), e, fetcher, NOW)).status, 202);
  assert.equal((await handle(asking(["appleskin@1"]), e, fetcher, NOW)).status, 429);
  const other = "f".repeat(32);
  assert.equal((await handle(asking(["waymap@2"], { device: other }), e, fetcher, NOW)).status, 202);
  assert.equal((await handle(asking(["appleskin@2"], { device: "e".repeat(32) }), e, fetcher, NOW)).status, 429);
});
