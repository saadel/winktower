import { router, Stack } from 'expo-router';
import { DarkTheme, DefaultTheme, ThemeProvider } from 'expo-router/react-navigation';
import * as Notifications from 'expo-notifications';
import { StatusBar } from 'expo-status-bar';
import { useEffect } from 'react';
import { useColorScheme } from 'react-native';

import '../push';
import { NIGHT, useColors } from '../ui';

export default function Layout() {
  // Tapping a push opens the request. It only shows it: answering still takes a press.
  const tapped = Notifications.useLastNotificationResponse();
  useEffect(() => {
    const id = tapped?.notification.request.content.data?.approval_id;
    if (typeof id !== 'string' || !/^[0-9a-f-]{36}$/i.test(id)) return;
    Notifications.clearLastNotificationResponse();
    router.navigate(`/approval/${id}`);
  }, [tapped]);

  const c = useColors();
  const base = useColorScheme() === 'dark' ? DarkTheme : DefaultTheme;
  const theme = { ...base, colors: { ...base.colors, background: c.bg, card: c.bg, text: c.text, border: c.border, primary: c.blue } };
  return (
    <ThemeProvider value={theme}>
      <Stack screenOptions={{ headerShadowVisible: false, headerStyle: { backgroundColor: NIGHT }, headerTintColor: '#FFFFFF', headerBackButtonDisplayMode: 'minimal' }}>
        <Stack.Screen name="index" options={{ title: 'Winktower' }} />
        <Stack.Screen name="pair" options={{ title: 'Pair with your Mac' }} />
        <Stack.Screen name="settings" options={{ title: 'Settings' }} />
        <Stack.Screen name="approval/[id]" options={{ title: '' }} />
      </Stack>
      <StatusBar style="light" />
    </ThemeProvider>
  );
}
