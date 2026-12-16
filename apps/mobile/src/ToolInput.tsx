// What the tool was asked to do, in full: this is what gets approved. The command or the edit
// comes first, then every other field.
import { useState } from 'react';
import { Pressable, Text, View } from 'react-native';

import { Group, styles, useColors } from './ui';

const ORDER = ['command', 'plan', 'file_path', 'old_string', 'new_string', 'content', 'edits'];
const rank = (key: string) => (ORDER.indexOf(key) + 1 || ORDER.length + 1);
/** Spells out control characters and text-direction marks, which can make a command look like another. */
const visible = (s: string) =>
  s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, (ch) => `\\u{${ch.charCodeAt(0).toString(16)}}`);
/** Laying out thousands of lines stalls the screen, so they come a page at a time. */
const PAGE = 300;

function Code({ text, sign, color }: { text: string; sign?: string; color?: string }) {
  const c = useColors();
  const [shown, setShown] = useState(PAGE);
  const lines = visible(text).split('\n');
  const left = lines.length - shown;
  return (
    <>
      <Text selectable style={[styles.mono, { color: color ?? c.text, paddingHorizontal: 16, paddingVertical: 10 }, color && { backgroundColor: color + '1A' }]}>
        {lines.slice(0, shown).map((l) => (sign ? `${sign} ${l}` : l)).join('\n')}
      </Text>
      {left > 0 && (
        <Pressable accessibilityRole="button" onPress={() => setShown(shown + PAGE * 4)} style={styles.row}>
          <Text style={[styles.title, { color: c.amber }]}>{`${left} more lines`}</Text>
        </Pressable>
      )}
    </>
  );
}

function Field({ name, value }: { name: string; value: unknown }) {
  const c = useColors();
  if (name === 'edits' && Array.isArray(value)) return value.map((e, i) => <View key={i}>{fields(e)}</View>);
  if (typeof value === 'string') {
    if (name === 'command' || name === 'plan' || name === 'file_path') return <Code text={value} />;
    if (name === 'old_string') return <Code text={value} sign="-" color={c.red} />;
    if (name === 'new_string' || name === 'content') return <Code text={value} sign="+" color={c.green} />;
  }
  return (
    <View style={styles.row}>
      <Text style={[styles.small, { color: c.dim }]}>{name.replaceAll('_', ' ')}</Text>
      <Text selectable style={{ fontSize: 15, lineHeight: 21, color: c.text }}>{typeof value === 'string' ? visible(value) : JSON.stringify(value, null, 2)}</Text>
    </View>
  );
}

/** An array, so `Group` can put a line between them. */
function fields(of: unknown) {
  if (!of || typeof of !== 'object' || Array.isArray(of)) return [<Code key="raw" text={typeof of === 'string' ? of : JSON.stringify(of, null, 2)} />];
  return Object.entries(of).sort(([a], [b]) => rank(a) - rank(b)).map(([k, v]) => <Field key={k} name={k} value={v} />);
}

export function ToolInput({ input, summary }: { input: unknown; summary: string }) {
  const empty = !input || (typeof input === 'object' && Object.keys(input).length === 0);
  return <Group>{fields(empty ? summary : input)}</Group>;
}
