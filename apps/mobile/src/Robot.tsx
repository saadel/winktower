// The app's face: the robot from the icon. Its body is assets/robot.png; the eyes and the lamp are
// drawn here, on the icon's 16-unit grid, so they can move.
import { useEffect, useState } from 'react';
import { AccessibilityInfo, Animated, Easing, Image, View } from 'react-native';

/** `lost`: the Mac can't be reached. */
export type Mood = 'asleep' | 'watching' | 'alert' | 'lost';

const listeners = new Set<() => void>();
/** Every robot on screen winks: an answer was sent. */
export const wink = () => listeners.forEach((l) => l());

function useReduceMotion() {
  const [reduce, setReduce] = useState(false);
  useEffect(() => {
    AccessibilityInfo.isReduceMotionEnabled().then(setReduce);
    const sub = AccessibilityInfo.addEventListener('reduceMotionChanged', setReduce);
    return () => sub.remove();
  }, []);
  return reduce;
}

const to = (value: Animated.Value, toValue: number, duration = 160, delay = 0) =>
  Animated.timing(value, { toValue, duration, delay, easing: Easing.inOut(Easing.quad), useNativeDriver: true });

export function Robot({ mood, size }: { mood: Mood; size: number }) {
  const reduce = useReduceMotion();
  const [{ lids, look, winking, lamp }] = useState(() => ({
    lids: new Animated.Value(1),
    look: new Animated.Value(0),
    winking: new Animated.Value(0),
    lamp: new Animated.Value(1),
  }));

  useEffect(() => {
    const awake = mood === 'watching' || mood === 'alert';
    const open = awake ? 1 : 0.16;
    const lit = { asleep: 0.35, watching: 0.8, alert: 1, lost: 0 }[mood];
    const settle = Animated.parallel([to(lids, open), to(look, 0), to(lamp, lit)]);
    const blink = [to(lids, 0.1, 80), to(lids, open, 120)];
    const idle = {
      asleep: [to(lamp, 0.1, 2200), to(lamp, lit, 2200)],
      watching: [to(look, -1, 260, 1400), to(look, 1, 420, 1500), ...blink, to(look, 0, 260, 1300), ...blink],
      alert: [to(lamp, 0.3, 450), to(lamp, 1, 450), to(lamp, 0.3, 450), to(lamp, 1, 450), ...blink],
      lost: [],
    }[mood];
    const run = reduce || !idle.length ? settle : Animated.sequence([settle, Animated.loop(Animated.sequence(idle))]);
    run.start();
    return () => run.stop();
  }, [mood, reduce, lids, look, lamp]);

  useEffect(() => {
    // Late enough to be seen when the answer came from another screen.
    const listener = () => Animated.sequence([to(winking, 1, 120, 250), to(winking, 0, 160, 800)]).start();
    listeners.add(listener);
    return () => void listeners.delete(listener);
  }, [winking]);

  const u = size / 16;
  const disc = (x: number, y: number, r: number) =>
    ({ position: 'absolute', left: (x - r) * u, top: (y - r) * u, width: 2 * r * u, height: 2 * r * u, borderRadius: r * u }) as const;
  const eye = { backgroundColor: mood === 'lost' ? '#5A638C' : '#FFC05E' };
  const moving = [{ translateX: look.interpolate({ inputRange: [-1, 1], outputRange: [-0.55 * u, 0.55 * u] }) }, { scaleY: lids }];
  return (
    <View accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={{ width: size, height: size }}>
      <Animated.View style={[disc(9.2, 1.1, 2), { backgroundColor: '#FFB34740', opacity: lamp }]} />
      <Image source={require('../assets/robot.png')} style={{ width: size, height: size }} />
      <View style={[disc(9.2, 1.1, 0.9), { backgroundColor: '#5A638C' }]} />
      <Animated.View style={[disc(9.2, 1.1, 0.9), { backgroundColor: '#FFC05E', opacity: lamp }]} />
      <Animated.View style={[disc(5.7, 6.85, 1.35), eye, { transform: moving }]} />
      <Animated.View style={[disc(10.2, 6.85, 1.35), eye, { transform: moving, opacity: winking.interpolate({ inputRange: [0, 1], outputRange: [1, 0] }) }]} />
      {/* The wink: the top half of a ring. */}
      <Animated.View style={{ position: 'absolute', left: 8.45 * u, top: 5.6 * u, width: 3.5 * u, height: 1.9 * u, overflow: 'hidden', opacity: winking }}>
        <View style={{ width: 3.5 * u, height: 3.5 * u, borderRadius: 1.75 * u, borderWidth: u, borderColor: '#FFC05E' }} />
      </Animated.View>
    </View>
  );
}
