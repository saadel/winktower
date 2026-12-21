import * as Haptics from 'expo-haptics';
import { useEffect, useState } from 'react';
import { Animated, Image, Platform, Pressable, StyleSheet, Text, useColorScheme, View } from 'react-native';

import type { Agent } from './api';
import { Mood, Robot } from './Robot';

/** The icon's night sky, in both themes: headers and the robot's scene. */
export const NIGHT = '#1B2347';
const ON_NIGHT = '#B9C2E4';

const light = { bg: '#EEF0F8', card: '#FFFFFF', code: '#F0F2FA', border: '#DBDFEE', button: '#E4E8F5', text: '#141831', dim: '#5B6180', amber: '#9A5C00', green: '#1B7D4D', onGreen: '#FFFFFF', red: '#C72F27', onRed: '#FFFFFF', blue: '#2862C8' };
const dark: typeof light = { bg: '#0B0E1C', card: '#171B30', code: '#0D1022', border: '#282E4B', button: '#2C3355', text: '#F1F3FC', dim: '#A2A9C6', amber: '#F2B35B', green: '#5CCB93', onGreen: '#062114', red: '#F47A72', onRed: '#2B0705', blue: '#7FA8FF' };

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
  const [scale] = useState(() => new Animated.Value(1));
  const press = (toValue: number) => Animated.spring(scale, { toValue, speed: 40, bounciness: 8, useNativeDriver: true }).start();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      onPressIn={() => {
        press(0.96);
        if (!quiet) tap();
      }}
      onPressOut={() => press(1)}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => ({ opacity: disabled ? 0.4 : pressed ? 0.8 : 1 })}>
      <Animated.View style={[styles.button, { backgroundColor: quiet ? 'transparent' : (color ?? c.button), transform: [{ scale }] }]}>
      <Text style={[styles.label, { color: textColor ?? c.text }]}>{label}</Text>
      {detail && <Text numberOfLines={2} style={[styles.small, { color: c.dim, textAlign: 'center' }]}>{detail}</Text>}
      </Animated.View>
    </Pressable>
  );
}

const quietly = (feedback: Promise<void>) => void feedback.catch(() => {});
export const tap = () => quietly(Haptics.selectionAsync());
export const cheer = () => quietly(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success));

const LOGO: Record<Agent, number> = {
  claude_code: require('../assets/agents/claude.png'),
  codex: require('../assets/agents/codex.png'),
  opencode: require('../assets/agents/opencode.png'),
  cursor: require('../assets/agents/cursor.png'),
  copilot: require('../assets/agents/copilot.png'),
  antigravity: require('../assets/agents/antigravity.png'),
  hermes: require('../assets/agents/hermes.png'),
};

/** Next to the agent's name, so it isn't read out. Hermes keeps black ink on a white badge. */
export function Logo({ agent, size = 24 }: { agent: Agent; size?: number }) {
  const c = useColors();
  if (agent === 'hermes') {
    const inner = size * 0.84;
    return (
      <View style={{ width: size, height: size, borderRadius: size * 0.22, backgroundColor: '#FFFFFF', alignItems: 'center', justifyContent: 'center' }}>
        <Image accessible={false} source={LOGO[agent]} tintColor="#000000" style={{ width: inner, height: inner }} />
      </View>
    );
  }
  return <Image accessible={false} source={LOGO[agent]} tintColor={c.text} style={{ width: size, height: size }} />;
}

/** The robot under its night sky, saying how things are. Runs on from the header.
 *  `big`: there is nothing else to show. */
export function Scene({ mood, title, detail, big }: { mood: Mood; title: string; detail?: string; big?: boolean }) {
  const align = big ? 'center' : 'left';
  return (
    <View style={{ backgroundColor: NIGHT, marginHorizontal: -16, marginTop: -16, paddingHorizontal: 20, paddingTop: big ? 56 : 8, paddingBottom: big ? 64 : 20, borderBottomLeftRadius: 28, borderBottomRightRadius: 28 }}>
      {/* Pulling down shows more sky. */}
      <View style={{ position: 'absolute', left: 0, right: 0, bottom: '100%', height: 800, backgroundColor: NIGHT }} />
      <View style={{ flexDirection: big ? 'column' : 'row', alignItems: 'center', gap: big ? 32 : 18 }}>
        <Robot key={align} mood={mood} size={big ? 220 : 104} />
        <View accessibilityLiveRegion="polite" style={[{ gap: 4 }, !big && { flex: 1 }]}>
          <Text accessibilityRole="header" style={{ fontSize: 24, lineHeight: 29, fontWeight: '700', color: '#FFFFFF', textAlign: align }}>{title}</Text>
          {!!detail && <Text style={{ fontSize: 15, lineHeight: 20, color: ON_NIGHT, textAlign: align }}>{detail}</Text>}
        </View>
      </View>
    </View>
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
  group: { borderRadius: 18, overflow: 'hidden' },
  row: { minHeight: 52, paddingHorizontal: 16, paddingVertical: 10, justifyContent: 'center', gap: 2 },
  line: { flexDirection: 'row', alignItems: 'baseline', gap: 8 },
  caption: { paddingHorizontal: 16 },
  button: { minHeight: 50, borderRadius: 16, alignItems: 'center', justifyContent: 'center', paddingHorizontal: 12, paddingVertical: 8 },
  label: { fontSize: 17, fontWeight: '600', textAlign: 'center' },
  title: { fontSize: 17, fontWeight: '600' },
  body: { fontSize: 17 },
  small: { fontSize: 13, lineHeight: 18 },
  mono: { fontFamily: Platform.OS === 'ios' ? 'Menlo' : 'monospace', fontSize: 14, lineHeight: 20 },
  input: { fontSize: 17, minHeight: 52, paddingHorizontal: 16, paddingVertical: 12 },
});
