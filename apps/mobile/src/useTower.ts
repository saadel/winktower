// One live copy of every paired computer's state, shared by every screen.
import { useSyncExternalStore } from 'react';
import { AccessibilityInfo, AppState, LayoutAnimation } from 'react-native';

import { ApiError, Creds, getState, getTowers, Snapshot, watchEvents } from './api';

const RETRY_MS = 3000;

/** One computer, as last heard. */
export type Live = { creds: Creds; snapshot: Snapshot | null; error: Error | null; /** When the snapshot arrived. */ at: number };

/** `snapshot` merges every computer's, each item tagged with where it came from. */
type Towers = { snapshot: Snapshot | null; towers: Live[] };

const EMPTY: Towers = { snapshot: null, towers: [] };
let state = EMPTY;
let run: AbortController | undefined;
const listeners = new Set<() => void>();

let reduceMotion = false;
AccessibilityInfo.isReduceMotionEnabled().then((on) => (reduceMotion = on), () => {});
AccessibilityInfo.addEventListener('reduceMotionChanged', (on) => (reduceMotion = on));

const shown = (s: Snapshot | null) => s && [...s.approvals.map((a) => a.id), ...s.sessions.map((x) => x.key + x.state)].join();

function merge(towers: Live[]): Snapshot | null {
  const heard = towers.filter((t) => t.snapshot);
  if (!heard.length) return null;
  const tower = (t: Live) => t.creds.baseUrl;
  return {
    sessions: heard.flatMap((t) => t.snapshot!.sessions.map((s) => ({ ...s, tower: tower(t) }))),
    approvals: heard.flatMap((t) => t.snapshot!.approvals.map((a) => ({ ...a, tower: tower(t) }))).sort((a, b) => a.created_at.localeCompare(b.created_at)),
  };
}

const set = (towers: Live[]) => {
  const snapshot = merge(towers);
  // Cards slide in and out instead of jumping.
  if (!reduceMotion && state.snapshot && shown(state.snapshot) !== shown(snapshot)) LayoutAnimation.configureNext(LayoutAnimation.Presets.easeInEaseOut);
  state = { snapshot, towers };
  listeners.forEach((l) => l());
};
const update = (baseUrl: string, change: Partial<Live>) => set(state.towers.map((t) => (t.creds.baseUrl === baseUrl ? { ...t, ...change } : t)));

export const isUnpaired = (t: Live) => t.error instanceof ApiError && t.error.status === 401;

/** For each computer: fetch now, then follow its event stream; on any failure, start over in 3 s. */
export async function refresh(): Promise<void> {
  run?.abort();
  const { signal } = (run = new AbortController());
  const all = await getTowers();
  if (signal.aborted) return;
  // Keep what we last heard from computers that are still paired.
  set(all.map((creds) => state.towers.find((t) => t.creds.baseUrl === creds.baseUrl) ?? { creds, snapshot: null, error: null, at: 0 }));
  await Promise.all(
    all.map((creds) => {
      const live = () => state.towers.find((t) => t.creds.baseUrl === creds.baseUrl);
      const show = (snapshot: Snapshot) => {
        if (!signal.aborted) update(creds.baseUrl, { snapshot, error: null, at: Date.now() });
      };
      const fail = (error: Error) => {
        if (!signal.aborted) update(creds.baseUrl, { error });
      };
      const load = () => getState(creds).then(show, fail);
      const first = load();
      (async () => {
        await first;
        // Retrying can't fix a revoked phone.
        for (let t = live(); !signal.aborted && t && !isUnpaired(t); t = live()) {
          if (!t.error) await watchEvents(creds, show, signal).catch(() => {});
          await new Promise((r) => setTimeout(r, RETRY_MS));
          if (!signal.aborted) await load();
        }
      })();
      return first;
    }),
  );
}

const stop = () => {
  run?.abort();
  run = undefined;
};

AppState.addEventListener('change', (s) => {
  // Not 'inactive': the Face ID prompt causes that.
  if (s === 'background') stop();
  else if (s === 'active' && listeners.size > 0 && !run) refresh();
});

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!run) refresh();
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      stop();
      state = EMPTY;
    }
  };
}

/** Drop a request we just answered, without waiting for its computer to say so. */
export function forget(id: string) {
  set(state.towers.map((t) => (t.snapshot ? { ...t, snapshot: { ...t.snapshot, approvals: t.snapshot.approvals.filter((a) => a.id !== id) } } : t)));
}

export function useTower() {
  return useSyncExternalStore(subscribe, () => state);
}