// One live copy of the tower's state, shared by every screen.
import { useSyncExternalStore } from 'react';
import { AccessibilityInfo, AppState, LayoutAnimation } from 'react-native';

import { ApiError, getState, Snapshot, watchEvents } from './api';

const RETRY_MS = 3000;

type Tower = { snapshot: Snapshot | null; error: Error | null; /** When the snapshot arrived. */ at: number };

const EMPTY: Tower = { snapshot: null, error: null, at: 0 };
let tower = EMPTY;
let run: AbortController | undefined;
const listeners = new Set<() => void>();

let reduceMotion = false;
AccessibilityInfo.isReduceMotionEnabled().then((on) => (reduceMotion = on));
AccessibilityInfo.addEventListener('reduceMotionChanged', (on) => (reduceMotion = on));

const shown = ({ snapshot: s }: Tower) => s && [...s.approvals.map((a) => a.id), ...s.sessions.map((x) => x.key + x.state)].join();

const set = (next: Tower) => {
  // Cards slide in and out instead of jumping.
  if (!reduceMotion && tower.snapshot && shown(tower) !== shown(next)) LayoutAnimation.configureNext(LayoutAnimation.Presets.easeInEaseOut);
  tower = next;
  listeners.forEach((l) => l());
};
const unpaired = (e: Error | null) => e instanceof ApiError && e.status === 401;

/** Fetch now, then follow the event stream; on any failure, start over in 3 s. */
export function refresh(): Promise<void> {
  run?.abort();
  const { signal } = (run = new AbortController());
  const show = (snapshot: Snapshot) => {
    if (!signal.aborted) set({ snapshot, error: null, at: Date.now() });
  };
  const fail = (error: Error) => {
    if (!signal.aborted) set({ ...tower, error });
  };
  const load = () => getState().then(show, fail);
  const first = load();
  (async () => {
    await first;
    // Retrying can't fix a revoked phone.
    while (!signal.aborted && !unpaired(tower.error)) {
      if (!tower.error) await watchEvents(show, signal).catch(() => {});
      await new Promise((r) => setTimeout(r, RETRY_MS));
      if (!signal.aborted) await load();
    }
  })();
  return first;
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
      tower = EMPTY;
    }
  };
}

/** Drop a request we just answered, without waiting for the tower to say so. */
export function forget(id: string) {
  const { snapshot } = tower;
  if (snapshot) set({ ...tower, snapshot: { ...snapshot, approvals: snapshot.approvals.filter((a) => a.id !== id) } });
}

export function useTower() {
  const t = useSyncExternalStore(subscribe, () => tower);
  return { ...t, unpaired: unpaired(t.error) };
}
