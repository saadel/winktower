import { useState } from 'react';
import { KeyboardAvoidingView, Modal, Text, TextInput } from 'react-native';

import { AGENT_LABEL, Approval } from './api';
import { Button, styles, useColors } from './ui';

export function DenySheet({ approval, open, busy, onDeny, onClose }: {
  approval: Approval;
  open: boolean;
  busy: boolean;
  onDeny: (message?: string) => void;
  onClose: () => void;
}) {
  const c = useColors();
  const [reason, setReason] = useState('');
  return (
    <Modal visible={open} animationType="slide" presentationStyle="pageSheet" onRequestClose={onClose}>
      <KeyboardAvoidingView behavior="padding" style={[styles.screen, { flex: 1, paddingTop: 24, backgroundColor: c.bg }]}>
        <Text accessibilityRole="header" style={{ fontSize: 22, fontWeight: '700', color: c.text }}>Deny this request</Text>
        <Text numberOfLines={2} style={[styles.mono, { color: c.dim }]}>{approval.summary}</Text>
        <TextInput accessibilityLabel="Reason" autoFocus multiline value={reason} onChangeText={setReason} placeholder={`Tell ${AGENT_LABEL[approval.agent]} what to do instead (optional)`} placeholderTextColor={c.dim} style={[styles.input, styles.group, { color: c.text, backgroundColor: c.card, minHeight: 110, textAlignVertical: 'top' }]} />
        <Button label="Deny" color={c.red} textColor={c.onRed} disabled={busy} onPress={() => onDeny(reason.trim() || undefined)} />
        <Button quiet label="Cancel" textColor={c.blue} onPress={onClose} />
      </KeyboardAvoidingView>
    </Modal>
  );
}
