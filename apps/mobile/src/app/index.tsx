import { Link, Redirect, router, Stack, useFocusEffect } from 'expo-router';
import { useCallback, useEffect, useState } from 'react';
import { Pressable, RefreshControl, ScrollView, Text, View } from 'react-native';

import { answerRequest } from '../answer';
import { AGENT_LABEL, Approval, Decision, getCreds, headline, isSample, PRIORITY, questionsOf, Session, SessionState, Snapshot, startSample } from '../api';
import { DenySheet } from '../DenySheet';
import { registerPush } from '../push';
import { QuestionForm } from '../QuestionForm';
import { ago, Button, Group, Logo, Scene, styles, tilde, useColors, useNow } from '../ui';
import { forget, refresh, useTower } from '../useTower';

const STATE: Record<SessionState, string> = {
  needs_approval: 'Needs approval',
  waiting_for_input: 'Your turn',
  working: 'Working',
  done: 'Done',
};

export default function Home() {
  const [paired, setPaired] = useState<string | null>();
  useFocusEffect(
    useCallback(() => {
      getCreds().then((creds) => setPaired(creds?.token ?? null));
    }, []),
  );
  if (paired === undefined) return null;
  // Keyed by the token: pairing again starts over with the new one.
  return paired ? <List key={paired} /> : <Redirect href="/pair" />;
}

/** How things are, in a glance. */
function scene(snapshot: Snapshot | null, trouble: 'unpaired' | 'unreachable' | null, since: string): Parameters<typeof Scene>[0] {
  if (trouble === 'unpaired') return { mood: 'lost', title: 'No longer paired', detail: 'This phone’s access was removed on the Mac.' };
  if (trouble) return { mood: 'lost', title: 'Can’t reach your Mac', detail: `Is it awake, with Tailscale on here and there? Still trying.${snapshot ? ` Last heard: ${since}.` : ''}` };
  if (!snapshot) return { mood: 'watching', title: 'Finding your Mac…' };
  const projects = (state: SessionState) => [...new Set(snapshot.sessions.filter((s) => s.state === state).map((s) => s.project))];
  const asking = snapshot.approvals.length;
  const yours = projects('waiting_for_input');
  const working = projects('working');
  const busy = working.length > 0 ? `Working in ${working.join(', ')}.` : undefined;
  if (asking) return { mood: 'alert', title: asking === 1 ? `${snapshot.approvals[0].project} needs you` : `${asking} requests need you`, detail: busy };
  if (yours.length) return { mood: 'watching', title: yours.length === 1 ? `Your turn in ${yours[0]}` : `Your turn in ${yours.length} projects`, detail: busy };
  if (working.length) return { mood: 'watching', title: 'Hard at work', detail: `${busy} Nothing needs you.` };
  return { mood: 'asleep', title: 'All quiet', detail: 'I’ll wake up when an agent needs you.' };
}

function List() {
  const c = useColors();
  const now = useNow();
  const { snapshot, error, unpaired, at } = useTower();
  const [pulling, setPulling] = useState(false);
  useEffect(() => {
    registerPush();
  }, []);

  const approvals = snapshot?.approvals ?? [];
  const waiting = new Set(approvals.map((a) => a.session_key));
  // Sessions with a request are already above, as the request.
  const sessions = (snapshot?.sessions ?? [])
    .filter((s) => !waiting.has(s.key))
    .sort((a, b) => PRIORITY[a.state] - PRIORITY[b.state] || b.updated_at.localeCompare(a.updated_at));

  return (
    <>
      <Stack.Screen
        options={{
          headerRight: () => (
            <Link href="/settings" style={{ color: '#FFFFFF', fontSize: 17, padding: 8 }}>Settings</Link>
          ),
        }}
      />
      <ScrollView
        contentInsetAdjustmentBehavior="automatic"
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={styles.screen}
        refreshControl={<RefreshControl tintColor="#FFFFFF" refreshing={pulling} onRefresh={() => { setPulling(true); refresh().finally(() => setPulling(false)); }} />}>
        <Scene big={approvals.length + sessions.length === 0} {...scene(snapshot, error && (unpaired ? 'unpaired' : 'unreachable'), ago(at, now))} />
        {unpaired && <Button label="Pair again" color={c.green} textColor={c.onGreen} onPress={() => router.push('/pair')} />}

        {isSample() && <Text style={[styles.small, { color: c.dim, textAlign: 'center' }]}>These are samples. Nothing here runs.</Text>}

        {approvals.map((a) => <Request key={a.id} approval={a} now={now} />)}

        {sessions.length > 0 && (
          <Group title={approvals.length > 0 ? 'Other sessions' : 'Sessions'}>
            {sessions.map((s) => <SessionRow key={s.key} session={s} now={now} />)}
          </Group>
        )}

        {isSample() && (
          <View>
            {snapshot && approvals.length === 0 && <Button quiet label="Show the samples again" textColor={c.blue} onPress={startSample} />}
            <Button quiet label="Pair with your Mac" textColor={c.blue} onPress={() => router.push('/pair')} />
          </View>
        )}
      </ScrollView>
    </>
  );
}

/** Lines of the summary a card shows. */
const SHOWN = 6;

/** Whether the card leaves anything out of what gets approved. */
function hasMore(a: Approval): boolean {
  const input = (a.tool_input ?? {}) as Record<string, unknown>;
  const rows = a.summary.split('\n').reduce((n, l) => n + Math.ceil(Math.max(l.length, 1) / 32), 0);
  return rows > SHOWN || input.command !== a.summary || Object.keys(input).some((k) => k !== 'command' && k !== 'description');
}

function Request({ approval: a, now }: { approval: Approval; now: number }) {
  const c = useColors();
  const [busy, setBusy] = useState(false);
  const [denying, setDenying] = useState(false);
  const answer = async (decision: Decision) => {
    setBusy(true);
    const result = await answerRequest(a.id, decision);
    setBusy(false);
    if (result === 'kept') return;
    setDenying(false);
    forget(a.id);
  };
  const questions = questionsOf(a);
  const top = (
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: 12 }}>
      <Logo agent={a.agent} size={28} />
      <View style={{ flex: 1 }}>
        <View style={styles.line}>
          <Text style={[styles.title, { color: c.text, flex: 1 }]}>{a.project}</Text>
          <Text style={[styles.small, { color: c.dim }]}>{ago(a.created_at, now)}</Text>
        </View>
        <Text style={[styles.small, { color: c.amber, fontWeight: '600' }]}>{headline(a)}</Text>
      </View>
    </View>
  );
  if (questions.length > 0) {
    return (
      <View style={[styles.group, { backgroundColor: c.card, padding: 16, gap: 12 }]}>
        {top}
        <QuestionForm questions={questions} busy={busy} onAnswer={answer} />
      </View>
    );
  }
  return (
    <View style={[styles.group, { backgroundColor: c.card, padding: 16, gap: 12 }]}>
      <Pressable
        accessibilityRole="button"
        accessibilityHint="Shows the whole request"
        onPress={() => router.push(`/approval/${a.id}`)}
        style={({ pressed }) => ({ gap: 10, opacity: pressed ? 0.6 : 1 })}>
        {top}
        <View style={{ backgroundColor: c.code, borderRadius: 12, padding: 12, gap: 6 }}>
          <Text numberOfLines={SHOWN} style={[styles.mono, { color: c.text }]}>{tilde(a.summary)}</Text>
          {hasMore(a) && <Text style={[styles.small, { color: c.blue, fontWeight: '600' }]}>Show the whole request</Text>}
        </View>
      </Pressable>
      <View style={{ flexDirection: 'row', gap: 12 }}>
        <View style={{ flex: 1 }}><Button label="Deny…" disabled={busy} onPress={() => setDenying(true)} /></View>
        <View style={{ flex: 1 }}><Button label="Allow" color={c.green} textColor={c.onGreen} disabled={busy} onPress={() => answer({ behavior: 'allow' })} /></View>
      </View>
      <DenySheet approval={a} open={denying} busy={busy} onClose={() => setDenying(false)} onDeny={(message) => answer({ behavior: 'deny', message })} />
    </View>
  );
}

function SessionRow({ session: s, now }: { session: Session; now: number }) {
  const c = useColors();
  const [open, setOpen] = useState(false);
  const color = { needs_approval: c.amber, waiting_for_input: c.green, working: c.blue, done: c.dim }[s.state];
  return (
    <Pressable accessible disabled={!s.last_message} onPress={() => setOpen(!open)} style={[styles.row, { flexDirection: 'row', justifyContent: 'flex-start', gap: 12 }]}>
      <View style={{ paddingTop: 8 }}><Logo agent={s.agent} /></View>
      <View style={{ flex: 1, gap: 2 }}>
      <View style={styles.line}>
        <Text style={[styles.body, { color: c.text, flex: 1 }]}>{s.project}</Text>
        <Text style={[styles.small, { color, fontWeight: '600' }]}>{STATE[s.state]}</Text>
      </View>
      <Text style={[styles.small, { color: c.dim }]}>
        {[AGENT_LABEL[s.agent], s.state === 'working' && s.last_tool, ago(s.updated_at, now)].filter(Boolean).join(' · ')}
      </Text>
      {!!s.last_message && <Text numberOfLines={open ? undefined : 2} style={{ fontSize: 15, lineHeight: 21, color: c.text, paddingTop: 2 }}>{s.last_message}</Text>}
      </View>
    </Pressable>
  );
}
