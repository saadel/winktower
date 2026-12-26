import { requireOptionalNativeModule } from 'expo-modules-core';

export type PinnedResponse = {
  status: number;
  ok: boolean;
  body: string;
};

type TowerPinNative = {
  pinnedFetch(
    url: string,
    method: string,
    headers: Record<string, string>,
    body: string | null,
    fingerprint: string,
    timeoutMs: number,
  ): Promise<PinnedResponse>;
};

const native = requireOptionalNativeModule<TowerPinNative>('TowerPin');

export const isPinningAvailable = () => Boolean(native);

export async function pinnedFetch(
  url: string,
  options: {
    method?: string;
    headers?: Record<string, string>;
    body?: string;
    fingerprint: string;
    timeoutMs?: number;
  },
): Promise<PinnedResponse> {
  if (!native) {
    throw new Error('Pinned TLS requires the Winktower iOS dev client build.');
  }
  return native.pinnedFetch(
    url,
    options.method ?? 'GET',
    options.headers ?? {},
    options.body ?? null,
    options.fingerprint,
    options.timeoutMs ?? 2500,
  );
}
