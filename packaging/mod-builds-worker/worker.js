// Mod-build service for RLMLauncher.
//
// The catalog remains in Horizon-RLM; the app and its workflow live in RLMLauncher.
// POST /v1/build { tag, mods: ["id@version", ...], native_mods?: ["id@version", ...], device } starts or finds a build.
// GET  /v1/build/<key> reports its state; GET .../<key>/ipa redirects to its artifact.
// POST .../<key>/cancel cancels a build only while its requesting device is its sole user.
//
// Configuration: REPO is the catalog repository (Horizon-RLM); BUILD_REPO and BUILD_REF
// identify the RLMLauncher repository and branch containing mod-build.yml. GITHUB_TOKEN
// needs Actions read/write access to BUILD_REPO. RATE_LIMITER is the atomic Durable Object.

export const WORKFLOW = "mod-build.yml";
const TAG = /^v\d{1,3}\.\d{1,3}\.\d{1,3}(-shared-worlds(-mods)?)?$/;
const MOD = /^([a-z0-9][a-z0-9_]{0,63})@([0-9A-Za-z][0-9A-Za-z.+_-]{0,31})$/;
const NATIVE_MOD = /^([a-z0-9][a-z0-9_-]{0,63})@([0-9A-Za-z][0-9A-Za-z.+_-]{0,31})$/;
const DEVICE = /^[0-9a-f]{32}$/;
const KEY = /^[0-9a-f]{24}$/;
const REPO = /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/;
const REF = /^(?!\.)(?!.*\.\.)(?!.*\/\.)(?!.*\.\/)(?!.*\.git$)[A-Za-z0-9._/-]{1,200}$/;
const FAILED_HOLD_MS = 60 * 60 * 1000;
const BUILDABLE_FRESH_MS = 10 * 60 * 1000;
const MOST_ATTEMPTS = 3;
const BUILD_CLAIM_TTL = 90 * 24 * 60 * 60 * 1000;
const API_PAGE_SIZE = 100;
const API_MAX_PAGES = 100;
export const buildableLists = new Map();
export const legacyBuildableLists = new Map();

const json = (body, status = 200) => new Response(JSON.stringify(body), {
  status,
  headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" },
});
const refuse = (status, error, more = {}) => json({ error, ...more }, status);
const number = (value, fallback) => {
  const n = Number.parseInt(value ?? "", 10);
  return Number.isFinite(n) && n >= 0 ? n : fallback;
};

export function readMods(mods, most) {
  if (!Array.isArray(mods) || mods.length === 0) return { error: "No mods were chosen." };
  if (mods.length > most) return { error: `A build takes at most ${most} mods.` };
  const seen = new Map();
  for (const mod of mods) {
    const match = typeof mod === "string" ? MOD.exec(mod) : null;
    if (!match) return { error: "A mod is not named as the catalog names it (id@version)." };
    if (seen.has(match[1])) return { error: `${match[1]} was chosen twice.` };
    seen.set(match[1], mod);
  }
  return { mods: [...seen.keys()].sort().map((id) => seen.get(id)) };
}

export function readNativeMods(mods, most) {
  if (mods == null) mods = [];
  if (!Array.isArray(mods)) return { error: "Legacy native mods must be a list of id@version names." };
  if (mods.length > most) return { error: `A build takes at most ${most} mods.` };
  const seen = new Map();
  for (const mod of mods) {
    const match = typeof mod === "string" ? NATIVE_MOD.exec(mod) : null;
    if (!match) return { error: "A legacy native mod is not named as id@version." };
    if (seen.has(match[1])) return { error: `${match[1]} was chosen twice.` };
    seen.set(match[1], mod);
  }
  return { mods: [...seen.keys()].sort().map((id) => seen.get(id)) };
}

export async function buildKey(tag, mods, nativeMods = []) {
  // Preserve every existing catalog-only build key. Legacy ids and exact versions become part
  // of the key only when present, so old builds cannot be mistaken for a build with .hnmods.
  const legacy = nativeMods.length ? `\nlegacy:${nativeMods.join(",")}` : "";
  const bytes = new TextEncoder().encode(`${tag}\n${mods.join(",")}${legacy}`);
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...hash.slice(0, 12)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function buildable(repo, ref, fetcher, now) {
  const cacheKey = `${repo}@${ref}`;
  const known = buildableLists.get(cacheKey);
  if (known && now - known.at < BUILDABLE_FRESH_MS) return known.ids;
  try {
    const response = await fetcher(`https://raw.githubusercontent.com/${repo}/${ref}/packaging/ios/catalog-buildable.json`, {
      headers: { "user-agent": "rlmlauncher-mod-builds" },
    });
    if (!response.ok) return known?.ids ?? null;
    const mods = (await response.json())?.mods;
    if (!mods || typeof mods !== "object" || Array.isArray(mods)) return known?.ids ?? null;
    const ids = new Set(Object.keys(mods));
    if (!ids.size) return known?.ids ?? null;
    buildableLists.set(cacheKey, { at: now, ids });
    return ids;
  } catch {
    return known?.ids ?? null;
  }
}

export function unbuildable(mods, ids) {
  if (!ids) return null;
  const not = mods.map((mod) => mod.split("@")[0]).filter((id) => !ids.has(id));
  if (!not.length) return null;
  return not.length === 1
    ? `${not[0]} can't be built into the app. Turn it off and build again.`
    : `${not.join(", ")} can't be built into the app. Turn them off and build again.`;
}

async function legacyBuildable(repo, ref, fetcher, now) {
  const cacheKey = `${repo}@${ref}:older`;
  const known = legacyBuildableLists.get(cacheKey);
  if (known && now - known.at < BUILDABLE_FRESH_MS) return known.mods;
  try {
    const response = await fetcher(`https://raw.githubusercontent.com/${repo}/${ref}/packaging/ios/registry/older.json`, {
      headers: { "user-agent": "rlmlauncher-mod-builds" },
    });
    if (!response.ok) return known?.mods ?? null;
    const projects = (await response.json())?.projects;
    if (!Array.isArray(projects)) return known?.mods ?? null;
    const mods = new Map();
    for (const project of projects) {
      if (project?.kind !== "native-mod" || typeof project.id !== "string" || !/^[a-z0-9][a-z0-9_-]{0,63}$/.test(project.id)) continue;
      const versions = new Set((Array.isArray(project.versions) ? project.versions : [])
        .filter((version) => version?.game === "26.3" &&
          typeof version?.version === "string" && /^[0-9A-Za-z][0-9A-Za-z.+_-]{0,31}$/.test(version.version) &&
          typeof version?.file?.name === "string" && version.file.name.endsWith(".hnmod") &&
          typeof version?.file?.url === "string" && version.file.url.startsWith("https://github.com/") && version.file.url.includes("/releases/download/") &&
          Number.isSafeInteger(version?.file?.size) && version.file.size > 0 &&
          typeof version?.file?.sha256 === "string" && /^[a-fA-F0-9]{64}$/.test(version.file.sha256))
        .map((version) => version.version));
      if (versions.size) mods.set(project.id, versions);
    }
    // An empty but well-formed snapshot is authoritative: it means no legacy package is
    // currently eligible. Do not confuse it with an unavailable or malformed snapshot.
    legacyBuildableLists.set(cacheKey, { at: now, mods });
    return mods;
  } catch {
    return known?.mods ?? null;
  }
}

function unbuildableNative(mods, registry) {
  if (!registry) return null;
  const not = mods.filter((mod) => {
    const [id, version] = mod.split("@");
    return !registry.get(id)?.has(version);
  });
  if (!not.length) return null;
  return not.length === 1
    ? `${not[0]} isn't in the verified older-format registry for this game.`
    : `${not.join(", ")} aren't in the verified older-format registry for this game.`;
}

function settings(env) {
  const catalogRepo = env.REPO ?? "";
  const buildRepo = env.BUILD_REPO ?? "";
  const catalogRef = env.CATALOG_REF ?? "";
  const buildRef = env.BUILD_REF ?? "";
  if (!REPO.test(catalogRepo) || !REF.test(catalogRef) || !REPO.test(buildRepo) || !REF.test(buildRef) || !env.GITHUB_TOKEN) return null;
  return {
    catalogRepo,
    catalogRef,
    buildRepo,
    buildRef,
    token: env.GITHUB_TOKEN,
    perDevice: number(env.PER_DEVICE_PER_DAY, 6),
    perDay: number(env.PER_DAY, 300),
    maxMods: number(env.MAX_MODS, 24),
  };
}

function github(repo, token, fetcher) {
  return (path, init = {}) => fetcher(`https://api.github.com/repos/${repo}${path}`, {
    ...init,
    headers: {
      authorization: `Bearer ${token}`,
      accept: "application/vnd.github+json",
      "x-github-api-version": "2022-11-28",
      "user-agent": "rlmlauncher-mod-builds",
      ...(init.headers ?? {}),
    },
  });
}

async function pages(api, path, field) {
  const all = [];
  for (let page = 1; page <= API_MAX_PAGES; page++) {
    const separator = path.includes("?") ? "&" : "?";
    const response = await api(`${path}${separator}per_page=${API_PAGE_SIZE}&page=${page}`);
    if (!response.ok) throw new Error(`GitHub answered ${response.status} while listing ${field}`);
    const items = (await response.json())?.[field] ?? [];
    all.push(...items);
    if (items.length < API_PAGE_SIZE) return all;
  }
  throw new Error(`GitHub returned more than ${API_PAGE_SIZE * API_MAX_PAGES} ${field}; refusing an incomplete lookup`);
}

async function artifact(api, key, buildRef) {
  const artifacts = await pages(api, `/actions/artifacts?name=mod-build-${key}`, "artifacts");
  const candidates = artifacts.filter((a) => !a.expired && a.name === `mod-build-${key}` &&
    Number.isSafeInteger(a.size_in_bytes) && a.size_in_bytes > 0 &&
    a.workflow_run?.id && a.workflow_run?.head_branch === buildRef &&
    a.workflow_run?.head_repository_id === a.workflow_run?.repository_id)
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
  for (const candidate of candidates) {
    const response = await api(`/actions/runs/${candidate.workflow_run.id}`);
    if (!response.ok) continue;
    const run = await response.json();
    // GitHub's workflow-run API returns the plain workflow path (without @refs/...)
    // on real runs. Accept the ref-suffixed form too for older API representations.
    const workflowPath = run.path?.split("@", 1)[0];
    if (run.display_title === `mod-build ${key}` && workflowPath === `.github/workflows/${WORKFLOW}` &&
        run.event === "workflow_dispatch" && run.status === "completed" &&
        run.conclusion === "success" && run.head_branch === buildRef) {
      return candidate;
    }
  }
  return null;
}

async function runOf(api, key) {
  const runs = await pages(api, `/actions/workflows/${WORKFLOW}/runs?event=workflow_dispatch`, "workflow_runs");
  const found = runs.find((r) => r.display_title === `mod-build ${key}`) ?? null;
  if (!found) return null;
  const asked = Date.parse(found.created_at);
  const ahead = runs.filter((r) => r.id !== found.id && r.status !== "completed" &&
    typeof r.display_title === "string" && r.display_title.startsWith("mod-build ") &&
    Date.parse(r.created_at) < asked).length;
  return { ...found, ahead };
}

async function failure(api, id) {
  const plain = { reason: "The build failed.", unstarted: false };
  try {
    const response = await api(`/actions/runs/${id}/jobs?per_page=30`);
    if (!response.ok) return plain;
    const { jobs = [] } = await response.json();
    for (const job of jobs) {
      const step = (job.steps ?? []).find((s) => s.conclusion === "failure");
      if (step) return { reason: `The build failed at: ${step.name}.`, unstarted: false };
    }
    if (jobs.some((j) => j.conclusion === "cancelled" && (j.steps ?? []).length === 0)) {
      return { reason: "GitHub had no machine free for the build.", unstarted: true };
    }
    const job = jobs.find((j) => j.conclusion && j.conclusion !== "success");
    return job ? { reason: `The build ${job.conclusion.replace("_", " ")}.`, unstarted: false } : plain;
  } catch {
    return plain;
  }
}

export async function state(api, rateLimiter, key, buildRef) {
  const claim = await buildClaim(rateLimiter, key);
  const file = await artifact(api, key, buildRef);
  if (file) return { key, state: "ready", size: file.size_in_bytes, expires: file.expires_at };
  const latest = await runOf(api, key);
  if (latest && latest.status !== "completed") {
    const since = latest.run_started_at ?? latest.created_at;
    if (latest.status === "in_progress") return { key, state: "building", since };
    return { key, state: "queued", since, ahead: latest.ahead ?? 0 };
  }
  if (latest && latest.conclusion !== "success") {
    if (claim.cancelledRunId === String(latest.id)) return { key, state: "none" };
    const why = await failure(api, latest.id);
    const attempt = latest.run_attempt ?? 1;
    if (why.unstarted && latest.conclusion === "failure" && attempt < MOST_ATTEMPTS) {
      const retryKey = `${latest.id}:${attempt}`;
      const reservation = await reserveRetry(rateLimiter, key, retryKey);
      if (!reservation.claimed) return { key, state: "queued" };
      const again = await api(`/actions/runs/${latest.id}/rerun-failed-jobs`, { method: "POST" });
      if (again.ok || again.status === 409) return { key, state: "queued" };
      await releaseRetry(rateLimiter, key, retryKey);
    }
    return { key, state: "failed", since: latest.updated_at, reason: why.reason };
  }
  if (claim.owner) return { key, state: "queued" };
  return { key, state: "none" };
}

const day = (now) => new Date(now).toISOString().slice(0, 10);

async function limiter(env) {
  if (!env.RATE_LIMITER) return null;
  const id = env.RATE_LIMITER.idFromName("rlmlauncher-mod-builds");
  return env.RATE_LIMITER.get(id);
}

async function reserveBuild(stub, s, device, key, now) {
  const response = await stub.fetch("https://rate-limiter/reserve", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device, day: day(now), perDevice: s.perDevice, perDay: s.perDay, now }),
  });
  if (!response.ok) throw new Error(`The rate-limit service answered ${response.status}.`);
  return response.json();
}

async function releaseBuild(stub, device, key) {
  await stub.fetch("https://rate-limiter/release", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device }),
  });
}

async function shareBuild(stub, key, device) {
  const response = await stub.fetch("https://rate-limiter/share", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, device }),
  });
  if (!response.ok) throw new Error(`The rate-limit service answered ${response.status}.`);
}

async function clearBuild(stub, key, olderThan = null) {
  await stub.fetch("https://rate-limiter/clear", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, olderThan }),
  });
}

async function buildClaim(stub, key) {
  const response = await stub.fetch(`https://rate-limiter/status?key=${encodeURIComponent(key)}`);
  if (!response.ok) throw new Error(`The rate-limit service answered ${response.status}.`);
  return response.json();
}

async function markCancelled(stub, key, runId) {
  await stub.fetch("https://rate-limiter/cancelled", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, runId: String(runId) }),
  });
}

async function reserveRetry(stub, key, attempt) {
  const response = await stub.fetch("https://rate-limiter/retry", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, attempt }),
  });
  if (!response.ok) throw new Error(`The rate-limit service answered ${response.status}.`);
  return response.json();
}

async function releaseRetry(stub, key, attempt) {
  await stub.fetch("https://rate-limiter/retry-release", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ key, attempt }),
  });
}

/** Durable Object-backed atomic reservation. KV is eventually consistent and cannot safely
 * enforce a global daily limit or serialize two identical build requests. */
export class BuildRateLimiter {
  constructor(ctx) { this.ctx = ctx; }

  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/reserve" && request.method === "POST") {
      const { key, device, day: date, perDevice, perDay, now } = await request.json();
      if (!KEY.test(key ?? "") || !DEVICE.test(device ?? "") || !/^\d{4}-\d{2}-\d{2}$/.test(date ?? "") ||
          !Number.isSafeInteger(perDevice) || !Number.isSafeInteger(perDay) || !Number.isFinite(now)) {
        return refuse(400, "Invalid rate-limit reservation.");
      }
      const result = await this.ctx.storage.transaction(async (txn) => {
        const buildKeyName = `b:${key}`;
        const previous = await txn.get(buildKeyName);
        if (previous && previous.expiresAt > now) {
          const shared = previous.shared || previous.device !== device;
          if (shared !== previous.shared) await txn.put(buildKeyName, { ...previous, shared });
          return { allowed: true, duplicate: true, owner: previous.device, shared };
        }
        const deviceKey = `d:${date}:${device}`;
        const globalKey = `g:${date}`;
        const mine = await txn.get(deviceKey);
      const total = await txn.get(globalKey);
        const used = mine?.count ?? 0;
        const all = total?.count ?? 0;
        if (used >= perDevice) return { allowed: false, error: `This device has started ${perDevice} builds today. Tomorrow there are more.` };
        if (all >= perDay) return { allowed: false, error: "Too many builds were asked for today. Tomorrow there are more." };
        const expiresAt = now + 2 * 24 * 60 * 60 * 1000;
        await txn.put(deviceKey, { count: used + 1, expiresAt });
        await txn.put(globalKey, { count: all + 1, expiresAt });
        await txn.put(buildKeyName, { device, shared: false, day: date, createdAt: now, expiresAt: now + BUILD_CLAIM_TTL });
        return { allowed: true, duplicate: false, owner: device, shared: false };
      });
      await this.ctx.storage.setAlarm(now + 24 * 60 * 60 * 1000);
      return Response.json(result);
    }
    if (url.pathname === "/share" && request.method === "POST") {
      const { key, device } = await request.json();
      if (!KEY.test(key ?? "") || !DEVICE.test(device ?? "")) return refuse(400, "Invalid build share.");
      await this.ctx.storage.transaction(async (txn) => {
        const name = `b:${key}`;
        const claim = await txn.get(name);
        if (claim && claim.expiresAt > Date.now() && claim.device !== device && !claim.shared) {
          await txn.put(name, { ...claim, shared: true });
        }
      });
      return Response.json({ shared: true });
    }
    if (url.pathname === "/clear" && request.method === "POST") {
      const { key, olderThan = null } = await request.json();
      if (!KEY.test(key ?? "") || (olderThan !== null && !Number.isFinite(olderThan))) return refuse(400, "Invalid build key.");
      await this.ctx.storage.transaction(async (txn) => {
        const name = `b:${key}`;
        const claim = await txn.get(name);
        if (claim && (olderThan === null || claim.createdAt <= olderThan)) await txn.delete(name);
      });
      return Response.json({ cleared: true });
    }
    if (url.pathname === "/release" && request.method === "POST") {
      const { key, device } = await request.json();
      if (!KEY.test(key ?? "") || !DEVICE.test(device ?? "")) return refuse(400, "Invalid reservation release.");
      await this.ctx.storage.transaction(async (txn) => {
        const name = `b:${key}`;
        const claim = await txn.get(name);
        if (!claim || claim.device !== device) return;
        await txn.delete(name);
        const deviceKey = `d:${claim.day}:${device}`;
        const globalKey = `g:${claim.day}`;
        const mine = await txn.get(deviceKey);
      const total = await txn.get(globalKey);
        if (mine) await txn.put(deviceKey, { ...mine, count: Math.max(0, mine.count - 1) });
        if (total) await txn.put(globalKey, { ...total, count: Math.max(0, total.count - 1) });
      });
      return Response.json({ released: true });
    }
    if (url.pathname === "/cancelled" && request.method === "POST") {
      const { key, runId } = await request.json();
      if (!KEY.test(key ?? "") || !/^\d+$/.test(runId ?? "")) return refuse(400, "Invalid cancellation record.");
      await this.ctx.storage.transaction(async (txn) => {
        const name = `b:${key}`;
        const claim = await txn.get(name);
        if (claim) await txn.put(name, { ...claim, cancelledRunId: runId });
      });
      return Response.json({ recorded: true });
    }
    if (url.pathname === "/retry" && request.method === "POST") {
      const { key, attempt } = await request.json();
      if (!KEY.test(key ?? "") || !/^\d+:\d+$/.test(attempt ?? "")) return refuse(400, "Invalid retry reservation.");
      const claimed = await this.ctx.storage.transaction(async (txn) => {
        const name = `r:${key}:${attempt}`;
        const existing = await txn.get(name);
        if (existing && existing.expiresAt > Date.now()) return false;
        await txn.put(name, { expiresAt: Date.now() + 2 * 24 * 60 * 60 * 1000 });
        return true;
      });
      await this.ctx.storage.setAlarm(Date.now() + 24 * 60 * 60 * 1000);
      return Response.json({ claimed });
    }
    if (url.pathname === "/retry-release" && request.method === "POST") {
      const { key, attempt } = await request.json();
      if (!KEY.test(key ?? "") || !/^\d+:\d+$/.test(attempt ?? "")) return refuse(400, "Invalid retry reservation.");
      await this.ctx.storage.delete(`r:${key}:${attempt}`);
      return Response.json({ released: true });
    }
    if (url.pathname === "/status" && request.method === "GET") {
      const key = url.searchParams.get("key") ?? "";
      if (!KEY.test(key)) return refuse(400, "Invalid build key.");
      const claim = await this.ctx.storage.get(`b:${key}`);
      if (!claim || claim.expiresAt <= Date.now()) return Response.json({ owner: null, shared: false, cancelledRunId: null });
      return Response.json({ owner: claim.device, shared: claim.shared, cancelledRunId: claim.cancelledRunId ?? null });
    }
    return refuse(404, "No such rate-limit operation.");
  }

  async alarm() {
    const now = Date.now();
    const entries = await this.ctx.storage.list();
    const expired = [];
    let nextExpiry = Infinity;
    for (const [key, value] of entries) {
      if (!value?.expiresAt) continue;
      if (value.expiresAt <= now) expired.push(key);
      else nextExpiry = Math.min(nextExpiry, value.expiresAt);
    }
    if (expired.length) await this.ctx.storage.delete(expired);
    if (Number.isFinite(nextExpiry)) await this.ctx.storage.setAlarm(nextExpiry);
    else await this.ctx.storage.deleteAlarm();
  }
}

async function start(request, s, api, fetcher, now, rateLimiter) {
  let body;
  try { body = await request.json(); } catch { return refuse(400, "The request is not JSON."); }
  const { tag, device } = body ?? {};
  if (typeof tag !== "string" || !TAG.test(tag)) return refuse(400, "This app's version has no builds with mods.");
  if (typeof device !== "string" || !DEVICE.test(device)) return refuse(400, "The request names no device.");
  const native = readNativeMods(body.native_mods, s.maxMods);
  if (native.error) return refuse(400, native.error);
  const catalog = Array.isArray(body.mods) && body.mods.length === 0 && native.mods.length
    ? { mods: [] }
    : readMods(body.mods, s.maxMods);
  if (catalog.error) return refuse(400, catalog.error);
  if (catalog.mods.length + native.mods.length === 0) return refuse(400, "No mods were chosen.");
  if (catalog.mods.length + native.mods.length > s.maxMods) return refuse(400, `A build takes at most ${s.maxMods} mods.`);
  const not = unbuildable(catalog.mods, catalog.mods.length
    ? await buildable(s.catalogRepo, s.catalogRef, fetcher, now)
    : new Set());
  if (not) return refuse(400, not);
  const oldRegistry = native.mods.length
    ? await legacyBuildable(s.catalogRepo, s.catalogRef, fetcher, now)
    : new Map();
  // Fail closed: without the checksummed registry snapshot the worker cannot prove which
  // archived package/version the iOS staging workflow is allowed to fetch.
  if (native.mods.length && !oldRegistry) {
    return refuse(503, "The older-format native mod registry is unavailable; try again later.");
  }
  const oldNot = unbuildableNative(native.mods, oldRegistry);
  if (oldNot) return refuse(400, oldNot);
  const key = await buildKey(tag, catalog.mods, native.mods);
  const known = await state(api, rateLimiter, key, s.buildRef);
  if (["ready", "queued", "building"].includes(known.state)) {
    if (known.state !== "ready") await shareBuild(rateLimiter, key, device);
    return json(known);
  }
  if (known.state === "failed" && now - Date.parse(known.since) < FAILED_HOLD_MS) return json(known);
  if (known.state === "failed") await clearBuild(rateLimiter, key, Date.parse(known.since));
  if (known.state === "none") {
    const previous = await buildClaim(rateLimiter, key);
    if (previous.cancelledRunId) await clearBuild(rateLimiter, key);
  }
  const reservation = await reserveBuild(rateLimiter, s, device, key, now);
  if (!reservation.allowed) return refuse(429, reservation.error);
  if (reservation.duplicate) return json({ key, state: "queued" });
  const asked = await api(`/actions/workflows/${WORKFLOW}/dispatches`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      ref: s.buildRef,
      inputs: {
        mods: catalog.mods.join(","),
        ...(native.mods.length ? { native_mods: native.mods.join(",") } : {}),
        key,
      },
    }),
  });
  if (asked.status === 404 || asked.status === 422) {
    await releaseBuild(rateLimiter, device, key);
    return refuse(400, "The RLMLauncher mod-build workflow is unavailable on the configured build branch.");
  }
  if (!asked.ok) {
    await releaseBuild(rateLimiter, device, key);
    return refuse(502, `GitHub did not start the build (${asked.status}).`);
  }
  return json({ key, state: "queued" }, 202);
}

async function cancel(request, rateLimiter, api, key) {
  let body;
  try { body = await request.json(); } catch { return refuse(400, "The request is not JSON."); }
  const device = body?.device;
  if (typeof device !== "string" || !DEVICE.test(device)) return refuse(400, "The request names no device.");
  const goesOn = (why) => json({ key, stopped: false, why });
  const claim = await buildClaim(rateLimiter, key);
  if (claim.owner !== device) return goesOn("Another player asked for this build first.");
  if (claim.shared) return goesOn("Another player is waiting for this build too.");
  const latest = await runOf(api, key);
  if (!latest) return goesOn("The build has not started yet.");
  if (latest.status === "completed") return goesOn("The build has ended.");
  const asked = await api(`/actions/runs/${latest.id}/cancel`, { method: "POST" });
  if (asked.status === 409) return goesOn("The build has ended.");
  if (!asked.ok) return refuse(502, `GitHub did not stop the build (${asked.status}).`);
  await markCancelled(rateLimiter, key, latest.id);
  return json({ key, stopped: true });
}

async function file(api, key, buildRef) {
  const found = await artifact(api, key, buildRef);
  if (!found) return refuse(404, "This build's file is gone: build it again.");
  const link = await api(`/actions/artifacts/${found.id}/zip`, { redirect: "manual" });
  const location = link.headers.get("location");
  if (link.status !== 302 || !location) return refuse(502, `GitHub did not hand the build's file over (${link.status}).`);
  return new Response(null, { status: 302, headers: { location, "cache-control": "no-store" } });
}

export async function handle(request, env, fetcher = fetch, now = Date.now()) {
  const url = new URL(request.url);
  const parts = url.pathname.split("/").filter(Boolean);
  if (!parts.length && request.method === "GET") return json({ service: "rlmlauncher-mod-builds", api: 1 });
  if (parts[0] !== "v1" || parts[1] !== "build" || parts.length > 4) return refuse(404, "No such address.");
  const s = settings(env);
  if (!s) return refuse(503, "The build service is not set up (REPO, CATALOG_REF, BUILD_REPO, BUILD_REF, GITHUB_TOKEN, RATE_LIMITER).");
  const api = github(s.buildRepo, s.token, fetcher);
  const rateLimiter = await limiter(env);
  if (!rateLimiter) return refuse(503, "The build service is not set up (no RATE_LIMITER store).");
  try {
    if (parts.length === 2) {
      if (request.method !== "POST") return refuse(405, "A build is asked for with POST.");
      return await start(request, s, api, fetcher, now, rateLimiter);
    }
    if (!KEY.test(parts[2])) return refuse(400, "That is not a build's key.");
    if (parts.length === 4 && parts[3] === "cancel") {
      if (request.method !== "POST") return refuse(405, "A build is stopped with POST.");
      return await cancel(request, rateLimiter, api, parts[2]);
    }
    if (request.method !== "GET") return refuse(405, "A build is read with GET.");
    if (parts.length === 3) return json(await state(api, rateLimiter, parts[2], s.buildRef));
    if (parts[3] === "ipa") return await file(api, parts[2], s.buildRef);
    return refuse(404, "No such address.");
  } catch (error) {
    return refuse(502, String(error?.message ?? error));
  }
}

export default { fetch: (request, env) => handle(request, env) };
