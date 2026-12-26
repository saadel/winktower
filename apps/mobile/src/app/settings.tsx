import { router } from 'expo-router';
import { useEffect, useState } from 'react';
import { Alert, ScrollView, Switch, Text, View } from 'react-native';

import { Creds, getActiveTransport, getNotify, getTowers, hasTailscale, isSample, Notify, setNotify, towerName, unpair } from '../api';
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
  const [towers, setTowers] = useState<Creds[]>([]);

  useEffect(() => {
    gateEnabled().then(setGateState);
    getTowers().then(setTowers);
    registerPush().then(setPush);
    getNotify().then(setNews, () => {});
  }, []);

  const choose = (next: Notify) => {
    setNews(next);
    setNotify(next).then(
      (missed) => {
        if (missed.length) Alert.alert('Saved with gaps', `Couldn’t reach ${missed.join(', ')}. Change it again when it’s awake.`);
      },
      (e: Error) => {
        setNews(news);
        Alert.alert('Not saved', e.message);
      },
    );
  };

  const forget = async (tower: Creds) => {
    const told = await unpair(tower);
    if (!told) Alert.alert('Unpaired here only', `${towerName(tower.baseUrl)} could not be reached. Revoke this phone in Winktower’s Settings → Devices there, or with towerd revoke.`);
    const left = await getTowers();
    if (left.length) setTowers(left);
    else router.dismissTo('/');
  };

  const askForget = (tower: Creds) =>
    Alert.alert(`Unpair from ${towerName(tower.baseUrl)}?`, 'This phone will no longer see or answer its requests.', [
      { text: 'Cancel', style: 'cancel' },
      { text: 'Unpair', style: 'destructive', onPress: () => forget(tower) },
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
      {isSample() ? (
        <Group title="Paired with">
          <View style={styles.row}><Text style={[styles.body, { color: c.text }]}>Sample requests</Text></View>
          <Button quiet label="Leave the samples" textColor={c.red} onPress={() => forget(towers[0])} />
        </Group>
      ) : (
        towers.map((t) => {
          const transport = getActiveTransport(t.baseUrl);
          const badge = transport === 'lan' ? 'Wi-Fi' : transport === 'ts' ? 'Tailscale' : undefined;
          const lanOnly = !hasTailscale(t);
          return (
            <Group
              key={t.baseUrl}
              title={towerName(t.baseUrl, t.name)}
              footer={lanOnly ? 'Paired on Local Wi-Fi only. Install Tailscale on both devices for away-from-home access.' : undefined}
            >
              <View style={[styles.row, { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 10 }]}>
                <Text selectable style={[styles.body, { color: c.text, flex: 1 }]}>{(t.lanEndpoint ?? t.baseUrl).replace(/^https?:\/\//, '')}</Text>
                {badge && (
                  <Text style={[styles.small, { color: transport === 'lan' ? c.green : c.blue, fontWeight: '600' }]}>
                    {badge}
                  </Text>
                )}
              </View>
              <Button quiet label="Unpair" textColor={c.red} onPress={() => askForget(t)} />
            </Group>
          );
        })
      )}
      {!isSample() && <Button quiet label="Pair another computer" textColor={c.blue} onPress={() => router.push('/pair')} />}
    </ScrollView>
  );
}
