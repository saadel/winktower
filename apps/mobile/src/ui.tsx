import { useEffect, useState } from 'react';
import { Platform, Pressable, StyleSheet, Text, useColorScheme, View } from 'react-native';

// The tray's palette.
const light = { bg: '#F0F1F5', card: '#FFFFFF', code: '#F0F1F5', border: '#DEDFE5', button: '#E6E7EC', text: '#16161A', dim: '#62636B', amber: '#9A5C00', green: '#1B7D4D', onGreen: '#FFFFFF', red: '#C72F27', onRed: '#FFFFFF', blue: '#2862C8' };
const dark: typeof light = { bg: '#111214', card: '#1C1D20', code: '#111214', border: '#2C2D31', button: '#34353A', text: '#F0F0F2', dim: '#A3A4AB', amber: '#F2B35B', green: '#5CCB93', onGreen: '#062114', red: '#F47A72', onRed: '#2B0705', blue: '#7FA8FF' };

export type Colors = typeof light;
export const useColors = (): Colors => (useColorScheme() === 'dark' ? dark : light);

/** `quiet`: no fill, for the choices next to the main ones. */
export function Button({ label, detail, onPress, color, textColor, disabled, quiet }: {
  label: string;
  detail?: string;
  onPress: () => void;
  color?: string;
  textColor?: string;
  disabled?: boolean;
  quiet?: boolean;
}) {
  const c = useColors();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [styles.button, { backgroundColor: quiet ? 'transparent' : (color ?? c.button), opacity: disabled ? 0.4 : pressed ? 0.6 : 1 }]}>
      <Text style={[styles.label, { color: textColor ?? c.text }]}>{label}</Text>
      {detail && <Text numberOfLines={2} style={[styles.small, { color: c.dim, textAlign: 'center' }]}>{detail}</Text>}
    </Pressable>
  );
}

/** Rows that belong together, with hairlines between them. */
export function Group({ title, footer, children }: { title?: string; footer?: string; children: React.ReactNode }) {
  const c = useColors();
  const rows = (Array.isArray(children) ? children.flat() : [children]).filter(Boolean);
  return (
    <View style={{ gap: 6 }}>
      {title && <Text accessibilityRole="header" style={[styles.small, styles.caption, { color: c.dim }]}>{title}</Text>}
      <View style={[styles.group, { backgroundColor: c.card }]}>
        {rows.map((row, i) => (
          <View key={i} style={i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderColor: c.border }}>{row}</View>
        ))}
      </View>
      {footer && <Text style={[styles.small, styles.caption, { color: c.dim }]}>{footer}</Text>}
    </View>
  );
}

/** Re-renders now and then, so ages stay true. */
export function useNow() {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

export function ago(time: string | number, now: number): string {
  const minutes = Math.floor((now - new Date(time).getTime()) / 60_000);
  if (minutes < 1) return 'now';
  if (minutes < 60) return `${minutes}m`;
  return minutes < 1440 ? `${Math.floor(minutes / 60)}h` : `${Math.floor(minutes / 1440)}d`;
}

/** `/Users/sam/code` → `~/code`, where space is short. */
export const tilde = (text: string) => text.replace(/\/(?:Users|home)\/[^/\s]+(?=\/)/g, '~');

export const styles = StyleSheet.create({
  screen: { padding: 16, gap: 20 },
  group: { borderRadius: 12, overflow: 'hidden' },
  row: { minHeight: 52, paddingHorizontal: 16, paddingVertical: 10, justifyContent: 'center', gap: 2 },
  line: { flexDirection: 'row', alignItems: 'baseline', gap: 8 },
  caption: { paddingHorizontal: 16 },
  button: { minHeight: 50, borderRadius: 12, alignItems: 'center', justifyContent: 'center', paddingHorizontal: 12, paddingVertical: 8 },
  label: { fontSize: 17, fontWeight: '600', textAlign: 'center' },
  title: { fontSize: 17, fontWeight: '600' },
  body: { fontSize: 17 },
  small: { fontSize: 13, lineHeight: 18 },
  mono: { fontFamily: Platform.OS === 'ios' ? 'Menlo' : 'monospace', fontSize: 14, lineHeight: 20 },
  input: { fontSize: 17, minHeight: 52, paddingHorizontal: 16, paddingVertical: 12 },
});
