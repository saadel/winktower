import { router, useLocalSearchParams } from 'expo-router';
import { useEffect, useState } from 'react';
import { Platform, ScrollView, Text, TextInput } from 'react-native';

import { ApiError, getCreds, isSample, pair, startSample } from '../api';
import { Button, Group, Scene, styles, useColors } from '../ui';

/** The Mac shows the code as "028 247". */
const digits = (s: string) => s.replace(/\D/g, '').slice(0, 6);

/** Also opened by `winktower://pair?url=…&code=…`. A link only fills the form: you press Pair. */
export default function Pair() {
  const c = useColors();
  const link = useLocalSearchParams<{ url?: string; code?: string }>();
  const [url, setUrl] = useState(link.url ?? '');
  const [code, setCode] = useState(digits(link.code ?? ''));
  const [name, setName] = useState(Platform.OS === 'ios' ? 'iPhone' : 'Android phone');
  const [current, setCurrent] = useState<string | null>();
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  // A link that arrives while this screen is already open.
  const [seen, setSeen] = useState(link);
  if (link.url !== seen.url || link.code !== seen.code) {
    setSeen(link);
    if (link.url) setUrl(link.url);
    if (link.code) setCode(digits(link.code));
  }

  useEffect(() => {
    getCreds().then((creds) => setCurrent(isSample() ? null : (creds?.baseUrl ?? null)));
  }, []);

  const submit = async () => {
    setBusy(true);
    setError('');
    try {
      await pair(url, code, name);
      router.dismissTo('/');
    } catch (e) {
      setError(e instanceof ApiError && e.status === 401 ? 'Wrong or expired code. Get a new one on your Mac.' : e instanceof ApiError || /ts\.net/.test((e as Error).message) ? (e as Error).message : 'Can’t reach that address. Is Tailscale on, here and on your Mac?');
    } finally {
      setBusy(false);
    }
  };

  const trySample = () => startSample().then(() => router.dismissTo('/'));

  const input = [styles.input, { color: c.text }];
  return (
    <ScrollView contentContainerStyle={styles.screen} keyboardShouldPersistTaps="handled" automaticallyAdjustKeyboardInsets contentInsetAdjustmentBehavior="automatic">
      <Scene mood="watching" title="Let’s find your Mac" detail="In Winktower on your Mac, open Settings → Devices and press “Pair a phone”. Scan the code with this phone’s camera, or type it here." />
      <Group title="Code" footer="Works once, for 5 minutes.">
        <TextInput accessibilityLabel="Pairing code" style={[input, styles.mono, { fontSize: 28, lineHeight: 36, letterSpacing: 6, textAlign: 'center' }]} value={code} onChangeText={(t) => setCode(digits(t))} placeholder="000000" placeholderTextColor={c.border} keyboardType="number-pad" textContentType="oneTimeCode" autoComplete="one-time-code" />
      </Group>
      <Group title="Mac address" footer="Both devices need Tailscale, signed in to the same account.">
        <TextInput accessibilityLabel="Mac address" style={input} value={url} onChangeText={setUrl} placeholder="https://your-mac.tailnet.ts.net" placeholderTextColor={c.dim} autoCapitalize="none" autoCorrect={false} keyboardType="url" />
      </Group>
      <Group title="Name of this phone">
        <TextInput accessibilityLabel="Name for this phone" style={input} value={name} onChangeText={setName} maxLength={40} />
      </Group>
      {current && <Text style={[styles.small, styles.caption, { color: c.amber }]}>This phone is paired with {current}. Pairing again replaces that.</Text>}
      {!!error && <Text accessibilityLiveRegion="polite" style={[styles.caption, { fontSize: 15, color: c.red }]}>{error}</Text>}
      <Button label={busy ? 'Pairing…' : 'Pair'} color={c.green} textColor={c.onGreen} onPress={submit} disabled={busy || !url || code.length !== 6} />
      {current === null && <Button quiet label="Try it with sample requests" textColor={c.blue} disabled={busy} onPress={trySample} />}
    </ScrollView>
  );
}
