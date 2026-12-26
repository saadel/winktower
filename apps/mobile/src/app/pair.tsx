import { router, useLocalSearchParams } from 'expo-router';
import { useEffect, useState } from 'react';
import { Platform, ScrollView, Text, TextInput } from 'react-native';

import { ApiError, getTowers, isSample, pair, pairWithUri, startSample, towerName } from '../api';
import { parsePairUri } from '../pairing';
import { Button, Group, Scene, styles, useColors } from '../ui';

/** The Mac shows legacy codes as "028 247". */
const digits = (s: string) => s.replace(/\D/g, '').slice(0, 6);

/** Opened manually or via `winktower://pair?v=1&…` (QR scan) / legacy `?url=…&code=…`. */
export default function Pair() {
  const c = useColors();
  const params = useLocalSearchParams<{ v?: string; name?: string; ts?: string; lan?: string; tok?: string; fp?: string; url?: string; code?: string }>();
  const [linkText, setLinkText] = useState('');
  const [url, setUrl] = useState(params.url ?? '');
  const [code, setCode] = useState(digits(params.code ?? ''));
  const [name, setName] = useState(Platform.OS === 'ios' ? 'iPhone' : 'Android phone');
  const [showLegacy, setShowLegacy] = useState(Boolean(params.url || params.code));
  const [current, setCurrent] = useState<string[]>();
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  // Reconstruct and validate a v1 URI if opened via OS camera deep link.
  const deepUri = (() => {
    if (!params.tok || (!params.lan && !params.ts)) return null;
    const q = new URLSearchParams();
    for (const k of ['v', 'name', 'ts', 'lan', 'tok', 'fp'] as const) {
      const v = params[k];
      if (v) q.set(k, v);
    }
    const parsed = parsePairUri(`winktower://pair?${q.toString()}`);
    return parsed?.version === 1 ? parsed : null;
  })();

  useEffect(() => {
    getTowers().then(
      (all) => setCurrent(isSample() ? [] : all.map((t) => towerName(t.baseUrl, t.name))),
      () => setCurrent([]),
    );
  }, []);

  const pairError = (e: unknown) =>
    e instanceof ApiError
      ? e.status === 410
        ? 'This pairing link expired. Generate a new QR code on your computer.'
        : e.status === 409
          ? 'This pairing link was already used. Generate a new one.'
          : e.message
      : (e as Error).message || 'Could not reach that computer on Wi-Fi or Tailscale.';

  const submitUri = async (raw: string) => {
    const parsed = parsePairUri(raw);
    if (!parsed) {
      setError('That does not look like a valid winktower://pair link.');
      return;
    }
    setBusy(true);
    setError('');
    try {
      if (parsed.version === 1) {
        await pairWithUri(parsed, name);
      } else {
        await pair(parsed.url, parsed.code, name);
      }
      router.dismissTo('/');
    } catch (e) {
      setError(pairError(e));
    } finally {
      setBusy(false);
    }
  };

  const submitDeep = async () => {
    if (!deepUri) return;
    setBusy(true);
    setError('');
    try {
      await pairWithUri(deepUri, name);
      router.dismissTo('/');
    } catch (e) {
      setError(pairError(e));
    } finally {
      setBusy(false);
    }
  };

  const submitLegacy = async () => {
    setBusy(true);
    setError('');
    try {
      await pair(url, code, name);
      router.dismissTo('/');
    } catch (e) {
      setError(
        e instanceof ApiError && e.status === 401
          ? 'Wrong or expired code. Get a new one.'
          : e instanceof ApiError || /ts\.net/.test((e as Error).message)
            ? (e as Error).message
            : 'Can’t reach that address. Is Tailscale on, here and on that computer?',
      );
    } finally {
      setBusy(false);
    }
  };

  const trySample = () => startSample().then(() => router.dismissTo('/'));
  const input = [styles.input, { color: c.text }];

  return (
    <ScrollView contentContainerStyle={styles.screen} keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets contentInsetAdjustmentBehavior="automatic">
      <Scene
        mood="watching"
        title={deepUri ? `Pair with ${deepUri.name}` : 'Let’s find your computer'}
        detail={
          deepUri
            ? `${deepUri.lan && deepUri.ts ? 'Connects on Local Wi-Fi (pinned TLS) with Tailscale fallback.' : deepUri.lan ? 'Connects on Local Wi-Fi (pinned TLS).' : 'Connects through Tailscale.'}`
            : 'Open Winktower on your Mac (Settings → Devices → Pair iPhone) or run towerd pair, then scan the QR code with your iPhone Camera or paste the pairing link below.'
        }
      />

      <Group title="Name of this phone">
        <TextInput accessibilityLabel="Name for this phone" style={input} value={name} onChangeText={setName} maxLength={40} />
      </Group>

      {deepUri ? (
        <Button label={busy ? 'Pairing…' : `Pair with ${deepUri.name}`} color={c.green} textColor={c.onGreen} onPress={submitDeep} disabled={busy} />
      ) : (
        <>
          <Group title="Pairing link" footer="Works on Local Wi-Fi (no Tailscale needed) or over Tailscale.">
            <TextInput
              accessibilityLabel="Paste pairing link"
              style={input}
              value={linkText}
              onChangeText={setLinkText}
              placeholder="winktower://pair?v=1&…"
              placeholderTextColor={c.dim}
              autoCapitalize="none"
              autoCorrect={false}
            />
          </Group>
          <Button label={busy ? 'Pairing…' : 'Pair with link'} color={c.green} textColor={c.onGreen} onPress={() => submitUri(linkText)} disabled={busy || !linkText.trim()} />
        </>
      )}

      {!deepUri && (
        <Button quiet label={showLegacy ? 'Hide manual Tailscale code' : 'Use 6-digit Tailscale code instead'} textColor={c.dim} onPress={() => setShowLegacy((v) => !v)} />
      )}

      {!deepUri && showLegacy && (
        <>
          <Group title="Code" footer="Legacy 6-digit code over Tailscale.">
            <TextInput accessibilityLabel="Pairing code" style={[input, styles.mono, { fontSize: 28, lineHeight: 36, letterSpacing: 6, textAlign: 'center' }]} value={code} onChangeText={(t) => setCode(digits(t))} placeholder="000000" placeholderTextColor={c.border} keyboardType="number-pad" textContentType="oneTimeCode" autoComplete="one-time-code" />
          </Group>
          <Group title="Tailscale address">
            <TextInput accessibilityLabel="Computer address" style={input} value={url} onChangeText={setUrl} placeholder="https://your-computer.tailnet.ts.net" placeholderTextColor={c.dim} autoCapitalize="none" autoCorrect={false} keyboardType="url" />
          </Group>
          <Button label={busy ? 'Pairing…' : 'Pair'} color={c.green} textColor={c.onGreen} onPress={submitLegacy} disabled={busy || !url || code.length !== 6} />
        </>
      )}

      {!!current?.length && <Text style={[styles.small, styles.caption, { color: c.dim }]}>Already paired with {current.join(', ')}. This adds another; the same address again replaces it.</Text>}
      {!!error && <Text accessibilityLiveRegion="polite" style={[styles.caption, { fontSize: 15, color: c.red }]}>{error}</Text>}
      {current?.length === 0 && <Button quiet label="Try it with sample requests" textColor={c.blue} disabled={busy} onPress={trySample} />}
    </ScrollView>
  );
}
