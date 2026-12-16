import { router } from 'expo-router';
import { useEffect, useState } from 'react';
import { Alert, ScrollView, Switch, Text, View } from 'react-native';

import { getCreds, getNotify, isSample, Notify, setNotify, unpair } from '../api';
import { gateEnabled, setGate } from '../gate';
import { registerPush } from '../push';
import { Button, Group, styles, useColors } from '../ui';

const NEWS: [keyof Notify, string][] = [
  ['requests', 'Permission requests'],
  ['questions', 'Questions'],
  ['finished', 'Agent finished'],
];

function Toggle({ label, value, disabled, onChange }: { label: string; value: boolean; disabled?: boolean; onChange: (on: boolean) => void }) {
  const c = useColors();
  return (
    <View style={[styles.row, { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 12 }]}>
      <Text style={[styles.body, { color: c.text, flex: 1 }]}>{label}</Text>
      <Switch accessibilityLabel={label} value={value} disabled={disabled} onValueChange={onChange} />
    </View>
  );
}

export default function Settings() {
  const c = useColors();
  const [gate, setGateState] = useState(true);
  const [push, setPush] = useState('Checking…');
  const [news, setNews] = useState<Notify>();
  const [mac, setMac] = useState('');

  useEffect(() => {
    gateEnabled().then(setGateState);
    getCreds().then((creds) => setMac(isSample() ? 'Sample requests' : creds?.baseUrl.replace('https://', '') ?? 'Not paired'));
    registerPush().then(setPush);
    getNotify().then(setNews, () => {});
  }, []);

  const choose = (next: Notify) => {
    setNews(next);
    setNotify(next).catch((e: Error) => {
      setNews(news);
      Alert.alert('Not saved', e.message);
    });
  };

  const forget = async () => {
    const told = await unpair();
    if (!told) Alert.alert('Unpaired here only', 'Your Mac could not be reached. Revoke this phone in Settings → Devices there.');
    router.dismissTo('/');
  };

  const askForget = () =>
    Alert.alert('Unpair this phone?', 'It will no longer see or answer requests.', [
      { text: 'Cancel', style: 'cancel' },
      { text: 'Unpair', style: 'destructive', onPress: forget },
    ]);
  return (
    <ScrollView contentContainerStyle={styles.screen} contentInsetAdjustmentBehavior="automatic">
      <Group footer="Asks for Face ID, Touch ID or your passcode before any answer is sent.">
        <Toggle label="Unlock to answer" value={gate} onChange={(on) => setGate(on).then(setGateState)} />
      </Group>
      <Group title="Notify me about" footer={push === 'On' ? undefined : push}>
        {NEWS.map(([key, label]) => (
          <Toggle key={key} label={label} value={news?.[key] ?? true} disabled={!news} onChange={(on) => news && choose({ ...news, [key]: on })} />
        ))}
      </Group>
      <Group title="Paired with">
        <View style={styles.row}><Text selectable style={[styles.body, { color: c.text }]}>{mac}</Text></View>
        <Button quiet label={isSample() ? 'Leave the samples' : 'Unpair this phone'} textColor={c.red} onPress={isSample() ? forget : askForget} />
      </Group>
    </ScrollView>
  );
}
