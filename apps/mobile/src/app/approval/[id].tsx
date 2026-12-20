import { router, Stack, useLocalSearchParams } from 'expo-router';
import { useEffect, useRef, useState } from 'react';
import { Alert, ScrollView, StyleSheet, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { answerRequest } from '../../answer';
import { AGENT_LABEL, Decision, headline, questionsOf, towerName } from '../../api';
import { DenySheet } from '../../DenySheet';
import { QuestionForm } from '../../QuestionForm';
import { ToolInput } from '../../ToolInput';
import { ago, Button, Group, Logo, styles, tilde, useColors, useNow } from '../../ui';
import { forget, useTower } from '../../useTower';

const toList = () => router.dismissTo('/');

export default function ApprovalRoute() {
  const { id } = useLocalSearchParams<{ id: string }>();
  // A second push can swap the id under an open screen: start over, don't reuse its state.
  return <ApprovalScreen key={id} id={id} />;
}

function ApprovalScreen({ id }: { id: string }) {
  const c = useColors();
  const now = useNow();
  const insets = useSafeAreaInsets();
  const { snapshot, towers } = useTower();
  const [denying, setDenying] = useState(false);
  const [busy, setBusy] = useState(false);
  // Set once we leave, so our own answer isn't reported as "answered elsewhere".
  const left = useRef(false);

  const approval = snapshot?.approvals.find((a) => a.id === id);
  // Wait for every paired computer to answer before calling a request gone.
  const gone = towers.length > 0 && towers.every((t) => t.snapshot || t.error) && !approval;

  const leave = (notice?: string) => {
    if (left.current) return;
    left.current = true;
    setDenying(false);
    if (notice) Alert.alert('No longer waiting', notice);
    toList();
    forget(id);
  };

  useEffect(() => {
    if (gone && !busy) leave('It was answered elsewhere, timed out or was withdrawn.');
  });

  const answer = async (decision: Decision) => {
    setBusy(true);
    if ((await answerRequest(approval!, decision)) !== 'kept') leave();
    setBusy(false);
  };

  if (!approval) {
    return (
      <View style={[styles.screen, { paddingTop: 40 }]}>
        <Text style={[styles.body, { color: c.dim, textAlign: 'center' }]}>{towers.some((t) => t.error) ? 'Can’t reach your computer. Retrying…' : 'Loading the request…'}</Text>
        <Button quiet label="Back to sessions" textColor={c.blue} onPress={toList} />
      </View>
    );
  }

  const questions = questionsOf(approval);
  const agent = AGENT_LABEL[approval.agent];
  const cwd = snapshot?.sessions.find((s) => s.key === approval.session_key && s.tower === approval.tower)?.cwd;
  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen options={{ title: approval.project }} />
      <ScrollView contentContainerStyle={styles.screen} contentInsetAdjustmentBehavior="automatic" automaticallyAdjustKeyboardInsets keyboardShouldPersistTaps="handled">
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: 12 }}>
          <Logo agent={approval.agent} size={32} />
          <View style={{ flex: 1, gap: 2 }}>
            <Text accessibilityRole="header" style={{ fontSize: 22, fontWeight: '700', color: c.text }}>{headline(approval)}</Text>
            <Text style={[styles.small, { color: c.dim }]}>{[towers.length > 1 && approval.tower && towerName(approval.tower), cwd && tilde(cwd), ago(approval.created_at, now)].filter(Boolean).join(' · ')}</Text>
          </View>
        </View>
        {questions.length > 0 ? (
          <View style={[styles.group, { backgroundColor: c.card, padding: 16 }]}>
            <QuestionForm questions={questions} busy={busy} onAnswer={answer} />
          </View>
        ) : (
          <ToolInput input={approval.tool_input} summary={approval.summary} />
        )}
        <Group footer={approval.always_label && !questions.length ? `Don’t ask again allows ${approval.always_label}.` : undefined}>
          {approval.always_label && !questions.length && (
            <Button quiet label="Allow, don’t ask again" textColor={c.green} disabled={busy} onPress={() => answer({ behavior: 'allow_always' })} />
          )}
          <Button quiet label={`Answer in ${agent} instead`} textColor={c.blue} disabled={busy} onPress={() => answer({ behavior: 'ask' })} />
        </Group>
      </ScrollView>

      {/* Always in thumb reach, however long the diff. */}
      {questions.length === 0 && <View style={{ flexDirection: 'row', gap: 12, padding: 12, paddingBottom: Math.max(insets.bottom, 12), backgroundColor: c.bg, borderTopWidth: StyleSheet.hairlineWidth, borderColor: c.border }}>
        <View style={{ flex: 1 }}><Button label="Deny…" disabled={busy} onPress={() => setDenying(true)} /></View>
        <View style={{ flex: 1 }}><Button label="Allow" color={c.green} textColor={c.onGreen} disabled={busy} onPress={() => answer({ behavior: 'allow' })} /></View>
      </View>}

      <DenySheet approval={approval} open={denying} busy={busy} onClose={() => setDenying(false)} onDeny={(message) => answer({ behavior: 'deny', message })} />
    </View>
  );
}
