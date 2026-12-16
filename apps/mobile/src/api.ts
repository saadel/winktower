// The tower's HTTP API. Types mirror crates/tower-core/src/model.rs. Screens only know
// `baseUrl`, so a relay can replace Tailscale by changing what gets paired.
import { fetch as streamingFetch } from 'expo/fetch';
import * as SecureStore from 'expo-secure-store';

import { decideSample, restartSample, sampleState, watchSample } from './sample';

/** As serialized. (`claude` is only the URL and session-key slug.) */
export type Agent = 'claude_code' | 'codex' | 'opencode' | 'cursor' | 'copilot' | 'antigravity';

export const AGENT_LABEL: Record<Agent, string> = {
  claude_code: 'Claude Code',
  codex: 'Codex',
  opencode: 'OpenCode',
  cursor: 'Cursor',
  copilot: 'GitHub Copilot',
  antigravity: 'Antigravity',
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

export type Snapshot = { sessions: Session[]; approvals: Approval[] };

export type Creds = { baseUrl: string; token: string; deviceId: string };

export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

const KEY = 'tower';
// The token can approve commands: never synced or restored to another phone.
const STORE = { keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY };

// Read from the Keychain once, not on every request.
let creds: Creds | undefined;

export async function getCreds(): Promise<Creds | null> {
  if (!creds) {
    const raw = await SecureStore.getItemAsync(KEY, STORE);
    if (raw) creds = JSON.parse(raw) as Creds;
  }
  return creds ?? null;
}

/** Stands in for a Mac, in memory only: closing the app ends it. */
const SAMPLE: Creds = { baseUrl: 'sample', token: 'sample', deviceId: 'sample' };
export const isSample = () => creds === SAMPLE;

/** Try the app without a Mac. Never takes the place of a real one. */
export async function startSample(): Promise<void> {
  if ((await getCreds()) && !isSample()) return;
  restartSample();
  creds = SAMPLE;
}

/** The token goes wherever this points, so: HTTPS, or a local address while developing. */
export function normalizeBaseUrl(input: string): string {
  const url = input.trim().replace(/\/+$/, '');
  if (/^https:\/\/[a-z0-9.-]+(:\d+)?$/i.test(url)) return url;
  if (__DEV__ && /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(url)) return url;
  throw new Error('Use the https://….ts.net address of your Mac.');
}

async function request(to: Pick<Creds, 'baseUrl'> & { token?: string }, path: string, method = 'GET', body?: unknown) {
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), 10_000);
  try {
    const res = await fetch(to.baseUrl + path, {
      method,
      signal: abort.signal,
      headers: {
        ...(body ? { 'Content-Type': 'application/json' } : {}),
        ...(to.token ? { Authorization: `Bearer ${to.token}` } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    });
    if (!res.ok) throw new ApiError(res.status, (await res.text()) || `HTTP ${res.status}`);
    return res.status === 204 ? undefined : await res.json();
  } finally {
    clearTimeout(timer);
  }
}

async function authed(path: string, method?: string, body?: unknown) {
  const creds = await getCreds();
  if (!creds) throw new ApiError(401, 'Not paired.');
  return request(creds, path, method, body);
}

export async function pair(address: string, code: string, name: string): Promise<void> {
  const baseUrl = normalizeBaseUrl(address);
  const out = await request({ baseUrl }, '/api/pair', 'POST', { pairing_code: code.trim(), name });
  const paired: Creds = { baseUrl, token: out.token, deviceId: out.device_id };
  await SecureStore.setItemAsync(KEY, JSON.stringify(paired), STORE);
  creds = paired;
}

/** Revoke on the Mac, then forget. Returns false if the Mac couldn't be told. */
export async function unpair(): Promise<boolean> {
  const old = await getCreds();
  if (isSample()) {
    creds = undefined;
    return true;
  }
  const told =
    !old ||
    (await request(old, `/api/devices/${old.deviceId}`, 'DELETE').then(
      () => true,
      (e) => e instanceof ApiError && e.status === 401,
    ));
  await SecureStore.deleteItemAsync(KEY, STORE);
  creds = undefined;
  return told;
}

export const getState = async (): Promise<Snapshot> => (isSample() ? sampleState() : authed('/api/state'));

/** `gone`: answered elsewhere, timed out or withdrawn. */
export async function decide(id: string, decision: Decision): Promise<'sent' | 'gone'> {
  if (isSample()) return decideSample(id, decision);
  try {
    await authed(`/api/approvals/${encodeURIComponent(id)}`, 'POST', decision);
    return 'sent';
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return 'gone';
    throw e;
  }
}

export async function setPushToken(expoPushToken: string): Promise<void> {
  const creds = await getCreds();
  if (!creds) return;
  await request(creds, `/api/devices/${creds.deviceId}/push-token`, 'POST', { expo_push_token: expoPushToken });
}

/** What this phone wants to hear about. */
export type Notify = { requests: boolean; questions: boolean; finished: boolean };

export async function getNotify(): Promise<Notify | undefined> {
  const me = (await getCreds())?.deviceId;
  if (isSample()) return undefined;
  const devices: { id: string; notify?: Notify }[] = await authed('/api/devices');
  return devices.find((d) => d.id === me)?.notify;
}

export async function setNotify(notify: Notify): Promise<void> {
  await authed(`/api/devices/${(await getCreds())?.deviceId}/notify`, 'POST', notify);
}

// The tower sends a keep-alive every 5 s; silence this long means the connection is dead.
const SILENT_MS = 12_000;

/** Every state change, pushed. Returns when the stream ends; throws when it can't be opened. */
export async function watchEvents(onSnapshot: (s: Snapshot) => void, signal: AbortSignal): Promise<void> {
  const creds = await getCreds();
  if (!creds || signal.aborted) return;
  if (isSample()) return watchSample(onSnapshot, signal);
  const abort = new AbortController();
  const stop = () => abort.abort();
  signal.addEventListener('abort', stop);
  let timer = setTimeout(stop, SILENT_MS);
  try {
    const res = await streamingFetch(`${creds.baseUrl}/api/events`, {
      headers: { Authorization: `Bearer ${creds.token}` },
      signal: abort.signal,
    });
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
