// Claude's questions: pick from its options or type an answer. Mirrors Approval::questions.
import { useState } from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';

import { Decision, Question } from './api';
import { Button, styles, tap, useColors } from './ui';

type Draft = { picked: string[]; typed: string };

/** A typed answer replaces a single choice, and adds to several. */
function answerOf(q: Question, { picked, typed }: Draft): string {
  const own = typed.trim();
  if (!q.multiSelect) return own || (picked[0] ?? '');
  return [...q.options.map((o) => o.label).filter((l) => picked.includes(l)), own].filter(Boolean).join(', ');
}

export function QuestionForm({ questions, busy, onAnswer }: { questions: Question[]; busy: boolean; onAnswer: (d: Decision) => void }) {
  const c = useColors();
  const [drafts, setDrafts] = useState<Draft[]>(() => questions.map(() => ({ picked: [], typed: '' })));
  const set = (i: number, d: Draft) => setDrafts((all) => all.map((old, j) => (i === j ? d : old)));
  const answers = questions.map((q, i) => [q.question, answerOf(q, drafts[i])] as const);

  return (
    <View style={{ gap: 20 }}>
      {questions.map((q, i) => {
        const { picked, typed } = drafts[i];
        const pick = (label: string) => {
          tap();
          if (!q.multiSelect) return set(i, { picked: [label], typed: '' });
          set(i, { typed, picked: picked.includes(label) ? picked.filter((l) => l !== label) : [...picked, label] });
        };
        return (
          <View key={q.question} style={{ gap: 8 }}>
            <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{q.question}</Text>
            {q.multiSelect && <Text style={[styles.small, { color: c.dim }]}>Choose any that apply</Text>}
            {q.options.map((o) => {
              const on = picked.includes(o.label) && (q.multiSelect || !typed.trim());
              return (
                <Pressable
                  key={o.label}
                  accessibilityRole={q.multiSelect ? 'checkbox' : 'radio'}
                  accessibilityState={{ checked: on }}
                  onPress={() => pick(o.label)}
                  style={({ pressed }) => [styles.row, { borderRadius: 10, borderWidth: 1.5, borderColor: on ? c.blue : 'transparent', backgroundColor: c.code, opacity: pressed ? 0.6 : 1 }]}>
                  <View style={styles.line}>
                    <Text style={[styles.body, { color: c.text, flex: 1 }]}>{o.label}</Text>
                    {on && <Text style={[styles.title, { color: c.blue }]}>✓</Text>}
                  </View>
                  {!!o.description && <Text style={[styles.small, { color: c.dim }]}>{o.description}</Text>}
                </Pressable>
              );
            })}
            <TextInput
              accessibilityLabel={`Your own answer: ${q.question}`}
              multiline
              value={typed}
              onChangeText={(t) => set(i, { picked, typed: t })}
              placeholder={q.multiSelect ? 'Add your own' : 'Or type your own answer'}
              placeholderTextColor={c.dim}
              style={[styles.input, { borderRadius: 10, backgroundColor: c.code, color: c.text }]}
            />
          </View>
        );
      })}
      <Button
        label={questions.length > 1 ? 'Send answers' : 'Send answer'}
        color={c.green}
        textColor={c.onGreen}
        disabled={busy || answers.some(([, a]) => !a)}
        onPress={() => onAnswer({ behavior: 'answer', answers: Object.fromEntries(answers) })}
      />
    </View>
  );
}
