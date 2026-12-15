import { Link, Redirect, router, Stack, useFocusEffect } from 'expo-router';
import { useCallback, useEffect, useState } from 'react';
import { Pressable, RefreshControl, ScrollView, Text, View } from 'react-native';

import { answerRequest } from '../answer';
import { AGENT_LABEL, Approval, Decision, getCreds, headline, PRIORITY, questionsOf, Session, SessionState } from '../api';
import { DenySheet } from '../DenySheet';
import { registerPush } from '../push';
import { QuestionForm } from '../QuestionForm';
import { ago, Button, Group, styles, tilde, useColors, useNow } from '../ui';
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
            <Link href="/settings" style={{ color: c.blue, fontSize: 17, padding: 8 }}>Settings</Link>
          ),
        }}
      />
      <ScrollView
        contentInsetAdjustmentBehavior="automatic"
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={styles.screen}
        refreshControl={<RefreshControl refreshing={pulling} onRefresh={() => { setPulling(true); refresh().finally(() => setPulling(false)); }} />}>
        {error && (
          <Group>
            <View style={styles.row}>
              <Text style={[styles.title, { color: c.red }]}>{unpaired ? 'This phone is no longer paired' : 'Can’t reach your Mac'}</Text>
              <Text style={[styles.small, { color: c.dim }]}>
                {unpaired
                  ? 'Its access was removed on the Mac.'
                  : `Check that the Mac is awake and Tailscale is on, here and there. Retrying.${snapshot ? ` Last update: ${ago(at, now)}.` : ''}`}
              </Text>
            </View>
            {unpaired && <Button quiet label="Pair again" textColor={c.blue} onPress={() => router.push('/pair')} />}
          </Group>
        )}

        {approvals.map((a) => <Request key={a.id} approval={a} now={now} />)}

        {sessions.length > 0 && (
          <Group title={approvals.length > 0 ? 'Other sessions' : 'Sessions'}>
            {sessions.map((s) => <SessionRow key={s.key} session={s} now={now} />)}
          </Group>
        )}

        {!snapshot && !error && <Text style={[styles.body, { color: c.dim, textAlign: 'center', paddingTop: 40 }]}>Connecting to your Mac…</Text>}
        {snapshot && approvals.length + sessions.length === 0 && (
          <View style={{ alignItems: 'center', gap: 6, paddingTop: 80, paddingHorizontal: 24 }}>
            <Text style={[styles.title, { color: c.text }]}>All quiet</Text>
            <Text style={{ fontSize: 15, lineHeight: 21, color: c.dim, textAlign: 'center' }}>No agents are running. When one asks for permission, it shows up here.</Text>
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
    <View>
      <View style={styles.line}>
        <Text style={[styles.title, { color: c.text, flex: 1 }]}>{a.project}</Text>
        <Text style={[styles.small, { color: c.dim }]}>{ago(a.created_at, now)}</Text>
      </View>
      <Text style={[styles.small, { color: c.amber, fontWeight: '600' }]}>{headline(a)}</Text>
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
        <View style={{ backgroundColor: c.code, borderRadius: 8, padding: 10, gap: 6 }}>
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
    <Pressable accessible disabled={!s.last_message} onPress={() => setOpen(!open)} style={styles.row}>
      <View style={styles.line}>
        <Text style={[styles.body, { color: c.text, flex: 1 }]}>{s.project}</Text>
        <Text style={[styles.small, { color, fontWeight: '600' }]}>{STATE[s.state]}</Text>
      </View>
      <Text style={[styles.small, { color: c.dim }]}>
        {[AGENT_LABEL[s.agent], s.state === 'working' && s.last_tool, ago(s.updated_at, now)].filter(Boolean).join(' · ')}
      </Text>
      {!!s.last_message && <Text numberOfLines={open ? undefined : 2} style={{ fontSize: 15, lineHeight: 21, color: c.text, paddingTop: 2 }}>{s.last_message}</Text>}
    </Pressable>
  );
}
