// The tower's HTTP API. Types mirror crates/tower-core/src/model.rs. Screens only know
// `baseUrl`, so a relay can replace Tailscale by changing what gets paired.
import { fetch as streamingFetch } from 'expo/fetch';
import * as SecureStore from 'expo-secure-store';

import { pinnedFetch } from '../modules/tower-pin';
import { ParsedPairUri } from './pairing';
import { decideSample, restartSample, sampleState, watchSample } from './sample';

/** As serialized. (`claude` is only the URL and session-key slug.) */
export type Agent = 'claude_code' | 'codex' | 'opencode' | 'cursor' | 'copilot' | 'antigravity' | 'hermes';

export const AGENT_LABEL: Record<Agent, string> = {
  claude_code: 'Claude Code',
  codex: 'Codex',
  opencode: 'OpenCode',
  cursor: 'Cursor',
  copilot: 'GitHub Copilot',
  antigravity: 'Antigravity',
  hermes: 'Hermes',
};

export type SessionState = 'working' | 'needs_approval' | 'waiting_for_input' | 'done';

/** SessionState::priority: what needs you first. */
export const PRIORITY: Record<SessionState, number> = {
  needs_approval: 0,
  waiting_for_input: 1,
  working: 2,
  done: 3,
};

export type Session = {
  key: string;
  agent: Agent;
  session_id: string;
  cwd: string | null;
  project: string;
  state: SessionState;
  last_tool: string | null;
  /** How the agent ended its last turn. */
  last_message?: string | null;
  started_at: string;
  updated_at: string;
  /** As `Approval.tower`. */
  tower?: string;
};

export type Approval = {
  id: string;
  session_key: string;
  agent: Agent;
  project: string;
  tool_name: string;
  summary: string;
  tool_input: unknown;
  created_at: string;
  suggestions: unknown[];
  always_label: string | null;
  /** The `baseUrl` of the computer it came from. Set here, not by the tower. */
  tower?: string;
};

export type Question = { question: string; options: { label: string; description?: string }[]; multiSelect?: boolean };

/** Approval::questions: what Claude asks, when it isn't asking for permission. */
export function questionsOf(a: Approval): Question[] {
  if (a.agent !== 'claude_code' || a.tool_name !== 'AskUserQuestion') return [];
  const { questions } = (a.tool_input ?? {}) as { questions?: Question[] };
  return Array.isArray(questions) ? questions.filter((q) => q?.question && Array.isArray(q.options)) : [];
}

/** Approval::headline. */
export function headline(a: Approval): string {
  const what =
    a.agent !== 'claude_code' ? undefined : { AskUserQuestion: 'has a question', ExitPlanMode: 'has a plan to approve' }[a.tool_name];
  return `${AGENT_LABEL[a.agent]} ${what ?? `wants ${a.tool_name}`}`;
}

export type Decision =
  | { behavior: 'allow' }
  | { behavior: 'allow_always' }
  | { behavior: 'answer'; answers: Record<string, string> }
  | { behavior: 'deny'; message?: string }
  | { behavior: 'ask' };

export type Snapshot = { rev?: number; sessions: Session[]; approvals: Approval[] };

export type Transport = 'lan' | 'ts';

export type Creds = {
  baseUrl: string;
  token: string;
  deviceId: string;
  name?: string;
  tsEndpoint?: string;
  lanEndpoint?: string;
  certFingerprint?: string;
};

/** `vps` for https://vps.tail1234.ts.net. */
export const towerName = (baseUrl: string, displayName?: string) =>
  displayName?.trim() || baseUrl.replace(/^https?:\/\//, '').split(/[.:]/)[0];

// Track the last working transport per paired host for UI badges.
const activeTransports = new Map<string, Transport>();
export const getActiveTransport = (baseUrl: string): Transport | undefined => activeTransports.get(baseUrl);
export const hasTailscale = (creds: Creds): boolean => Boolean(creds.tsEndpoint || /\.ts\.net/i.test(creds.baseUrl));

export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

const KEY = 'towers';
/** Before a phone could pair with more than one computer: a single `Creds`. */
const OLD_KEY = 'tower';
// The tokens can approve commands: never synced or restored to another phone.
const STORE = { keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY };

// Read from the Keychain once, not on every request.
let towers: Creds[] | undefined;

async function save(next: Creds[]) {
  await SecureStore.setItemAsync(KEY, JSON.stringify(next), STORE);
  await SecureStore.deleteItemAsync(OLD_KEY, STORE);
  towers = next;
}

/** Every computer this phone is paired with. */
export async function getTowers(): Promise<Creds[]> {
  if (!towers) {
    const raw = await SecureStore.getItemAsync(KEY, STORE);
    const old = raw ? null : await SecureStore.getItemAsync(OLD_KEY, STORE);
    if (old) await save([JSON.parse(old) as Creds]);
    else towers = raw ? (JSON.parse(raw) as Creds[]) : [];
  }
  return towers ?? [];
}

/** Stands in for a computer, in memory only: closing the app ends it. */
const SAMPLE: Creds = { baseUrl: 'sample', token: 'sample', deviceId: 'sample' };
export const isSample = () => towers?.[0] === SAMPLE;

/** Try the app without a computer. Never takes the place of a real one. */
export async function startSample(): Promise<void> {
  if ((await getTowers()).length && !isSample()) return;
  restartSample();
  towers = [SAMPLE];
}

/** The token goes wherever this points, so: HTTPS, or a local address while developing. */
export function normalizeBaseUrl(input: string): string {
  const url = input.trim().replace(/\/+$/, '');
  if (/^https:\/\/[a-z0-9.-]+(:\d+)?$/i.test(url)) return url;
  if (__DEV__ && /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(url)) return url;
  throw new Error('Use the https://….ts.net address of your computer.');
}

const LAN_TIMEOUT_MS = 2500;
const TS_TIMEOUT_MS = 10_000;

async function httpFetch(
  endpoint: string,
  path: string,
  method: string,
  headers: Record<string, string>,
  body: string | undefined,
  timeoutMs: number,
  fingerprint?: string,
): Promise<{ status: number; ok: boolean; body: string }> {
  if (fingerprint) {
    return pinnedFetch(endpoint + path, { method, headers, body, fingerprint, timeoutMs });
  }
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), timeoutMs);
  try {
    const res = await fetch(endpoint + path, { method, signal: abort.signal, headers, body });
    return { status: res.status, ok: res.ok, body: res.status === 204 ? '' : await res.text() };
  } finally {
    clearTimeout(timer);
  }
}

async function request(to: Partial<Creds> & Pick<Creds, 'baseUrl'>, path: string, method = 'GET', body?: unknown) {
  const headers: Record<string, string> = {
    ...(body ? { 'Content-Type': 'application/json' } : {}),
    ...(to.token ? { Authorization: `Bearer ${to.token}` } : {}),
  };
  const encoded = body ? JSON.stringify(body) : undefined;

  const candidates: { transport: Transport; url: string; timeoutMs: number; fp?: string }[] = [];
  if (to.lanEndpoint && to.certFingerprint) {
    candidates.push({ transport: 'lan', url: to.lanEndpoint, timeoutMs: LAN_TIMEOUT_MS, fp: to.certFingerprint });
  }
  const ts = to.tsEndpoint ?? (!to.lanEndpoint ? to.baseUrl : undefined);
  if (ts) {
    candidates.push({ transport: 'ts', url: ts, timeoutMs: TS_TIMEOUT_MS });
  }

  let lastErr: unknown;
  for (const c of candidates) {
    try {
      const res = await httpFetch(c.url, path, method, headers, encoded, c.timeoutMs, c.fp);
      activeTransports.set(to.baseUrl, c.transport);
      if (!res.ok) {
        let msg = res.body || `HTTP ${res.status}`;
        try {
          const parsed = JSON.parse(res.body) as { error?: string };
          if (parsed?.error) msg = parsed.error;
        } catch {}
        throw new ApiError(res.status, msg);
      }
      return res.status === 204 || !res.body ? undefined : JSON.parse(res.body);
    } catch (e) {
      // Auth/protocol errors come straight from the server; don't mask them by retrying another transport.
      if (e instanceof ApiError) throw e;
      lastErr = e;
    }
  }
  throw lastErr instanceof Error ? lastErr : new Error('Could not reach computer.');
}

/** Pair using a v1 QR link (`winktower://pair?v=1&...`): tries Local Wi-Fi (pinned TLS) first, falls back to Tailscale. */
export async function pairWithUri(uri: Extract<ParsedPairUri, { version: 1 }>, deviceName: string): Promise<void> {
  const candidates: { transport: Transport; url: string; fp?: string; timeoutMs: number }[] = [];
  if (uri.lan && uri.fp) {
    candidates.push({ transport: 'lan', url: uri.lan, fp: uri.fp, timeoutMs: LAN_TIMEOUT_MS });
  }
  if (uri.ts) {
    candidates.push({ transport: 'ts', url: uri.ts, timeoutMs: TS_TIMEOUT_MS });
  }
  if (!candidates.length) {
    throw new Error('This pairing link has no reachable address (missing certificate fingerprint for LAN).');
  }

  let lastErr: unknown;
  for (const c of candidates) {
    try {
      const res = await httpFetch(
        c.url,
        '/pair/exchange',
        'POST',
        { 'Content-Type': 'application/json' },
        JSON.stringify({ tok: uri.tok, name: deviceName }),
        c.timeoutMs,
        c.fp,
      );
      if (!res.ok) {
        let msg = res.body || `HTTP ${res.status}`;
        try {
          const parsed = JSON.parse(res.body) as { error?: string };
          if (parsed?.error) msg = parsed.error;
        } catch {}
        throw new ApiError(res.status, msg);
      }
      const out = JSON.parse(res.body) as { device_id: string; token: string };
      const baseUrl = uri.ts ?? uri.lan!;
      activeTransports.set(baseUrl, c.transport);
      const paired: Creds = {
        baseUrl,
        name: uri.name,
        tsEndpoint: uri.ts,
        lanEndpoint: uri.lan,
        certFingerprint: uri.fp,
        token: out.token,
        deviceId: out.device_id,
      };
      await save([...(isSample() ? [] : await getTowers()).filter((t) => t.baseUrl !== baseUrl), paired]);
      return;
    } catch (e) {
      if (e instanceof ApiError) throw e;
      lastErr = e;
    }
  }
  throw lastErr instanceof Error ? lastErr : new Error('Could not reach that computer on Wi-Fi or Tailscale.');
}

export async function pair(address: string, code: string, name: string): Promise<void> {
  const baseUrl = normalizeBaseUrl(address);
  const out = await request({ baseUrl }, '/api/pair', 'POST', { pairing_code: code.trim(), name });
  const paired: Creds = { baseUrl, token: out.token, deviceId: out.device_id };
  // Pairing the same computer again replaces it.
  await save([...(isSample() ? [] : await getTowers()).filter((t) => t.baseUrl !== baseUrl), paired]);
}

/** Revoke on that computer, then forget it. Returns false if it couldn't be told. */
export async function unpair(tower: Creds): Promise<boolean> {
  if (isSample()) {
    towers = undefined;
    return true;
  }
  const told = await request(tower, `/api/devices/${tower.deviceId}`, 'DELETE').then(
    () => true,
    (e) => e instanceof ApiError && e.status === 401,
  );
  await save((await getTowers()).filter((t) => t.baseUrl !== tower.baseUrl));
  return told;
}

export const getState = async (tower: Creds): Promise<Snapshot> => (isSample() ? sampleState() : request(tower, '/api/state'));

/** `gone`: answered elsewhere, timed out or withdrawn. */
export async function decide(a: Approval, decision: Decision): Promise<'sent' | 'gone'> {
  if (isSample()) return decideSample(a.id, decision);
  const tower = (await getTowers()).find((t) => t.baseUrl === a.tower);
  if (!tower) return 'gone';
  try {
    await request(tower, `/api/approvals/${encodeURIComponent(a.id)}`, 'POST', decision);
    return 'sent';
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return 'gone';
    throw e;
  }
}

/** Tells every computer. Returns the names of those that couldn't be told. */
export async function setPushToken(expoPushToken: string): Promise<string[]> {
  const all = await getTowers();
  const sent = await Promise.allSettled(all.map((t) => request(t, `/api/devices/${t.deviceId}/push-token`, 'POST', { expo_push_token: expoPushToken })));
  return all.filter((_, i) => sent[i].status === 'rejected').map((t) => towerName(t.baseUrl, t.name));
}

/** What this phone wants to hear about. The same everywhere. */
export type Notify = { requests: boolean; questions: boolean; finished: boolean };

/** As the first reachable computer has it. */
export async function getNotify(): Promise<Notify | undefined> {
  if (isSample()) return undefined;
  for (const t of await getTowers()) {
    const devices: { id: string; notify?: Notify }[] | undefined = await request(t, '/api/devices').catch(() => undefined);
    const mine = devices?.find((d) => d.id === t.deviceId)?.notify;
    if (mine) return mine;
  }
  return undefined;
}

/** Tells every computer. Returns the names of those that couldn't be told. */
export async function setNotify(notify: Notify): Promise<string[]> {
  const all = await getTowers();
  const sent = await Promise.allSettled(all.map((t) => request(t, `/api/devices/${t.deviceId}/notify`, 'POST', notify)));
  return all.filter((_, i) => sent[i].status === 'rejected').map((t) => towerName(t.baseUrl, t.name));
}

// The tower sends a keep-alive every 5 s; silence this long means the connection is dead.
const SILENT_MS = 12_000;

const LAN_POLL_WAIT_S = 20;
const LAN_POLL_TIMEOUT_MS = (LAN_POLL_WAIT_S + 5) * 1000;

/** Every state change, pushed. Uses SSE over Tailscale, or pinned-TLS long-poll on LAN-only hosts. */
export async function watchEvents(creds: Creds, onSnapshot: (s: Snapshot) => void, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return;
  if (isSample()) return watchSample(onSnapshot, signal);
  const streamUrl = creds.tsEndpoint ?? (!creds.lanEndpoint ? creds.baseUrl : undefined);
  if (!streamUrl) {
    // LAN-only: long-poll GET /api/state?since=<rev>&wait=20 over pinned TLS for <50ms updates.
    if (!creds.lanEndpoint || !creds.certFingerprint) return;
    let since = (await getState(creds)).rev ?? 0;
    while (!signal.aborted) {
      const res = await httpFetch(
        creds.lanEndpoint,
        `/api/state?since=${since}&wait=${LAN_POLL_WAIT_S}`,
        'GET',
        { Authorization: `Bearer ${creds.token}` },
        undefined,
        LAN_POLL_TIMEOUT_MS,
        creds.certFingerprint,
      );
      if (signal.aborted) return;
      if (!res.ok) throw new ApiError(res.status, res.body || `HTTP ${res.status}`);
      const snap = JSON.parse(res.body) as Snapshot;
      activeTransports.set(creds.baseUrl, 'lan');
      if (typeof snap.rev === 'number') since = snap.rev;
      onSnapshot(snap);
    }
    return;
  }
  const abort = new AbortController();
  const stop = () => abort.abort();
  signal.addEventListener('abort', stop);
  let timer = setTimeout(stop, SILENT_MS);
  try {
    const res = await streamingFetch(`${streamUrl}/api/events`, {
      headers: { Authorization: `Bearer ${creds.token}` },
      signal: abort.signal,
    });
    activeTransports.set(creds.baseUrl, 'ts');
    if (!res.ok || !res.body) throw new ApiError(res.status, `HTTP ${res.status}`);
    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      clearTimeout(timer);
      timer = setTimeout(stop, SILENT_MS);
      buffer += decoder.decode(value, { stream: true });
      const events = buffer.split('\n\n');
      buffer = events.pop() ?? '';
      // Each one is the full state, so only the latest counts.
      const latest = events.filter((e) => e.startsWith('event: changed\n')).pop();
      if (latest) onSnapshot(JSON.parse(latest.slice(latest.indexOf('data: ') + 6)));
    }
  } finally {
    clearTimeout(timer);
    signal.removeEventListener('abort', stop);
  }
}
