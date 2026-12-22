import Constants from 'expo-constants';
import * as Notifications from 'expo-notifications';
import { AndroidImportance, AndroidNotificationVisibility } from 'expo-notifications';
import { Platform } from 'react-native';

import { isSample, setPushToken } from './api';

try {
  Notifications.setNotificationHandler({
    handleNotification: async () => ({
      shouldShowBanner: true,
      shouldShowList: true,
      shouldPlaySound: true,
      shouldSetBadge: false,
    }),
  });
} catch {
  // Ignore if the native notifications module isn't ready yet during launch.
}

/** Ask for permission and tell the tower where to push. Returns what happened, for Settings. */
export async function registerPush(): Promise<string> {
  if (isSample()) return 'Starts once you pair with a computer.';
  try {
    if (Platform.OS === 'android') {
      // Matches `channelId` in push.rs. Commands stay off the lock screen.
      await Notifications.setNotificationChannelAsync('approvals', {
        name: 'Approvals',
        importance: AndroidImportance.MAX,
        lockscreenVisibility: AndroidNotificationVisibility.PRIVATE,
      });
    }
    let permission = await Notifications.getPermissionsAsync();
    if (!permission.granted) permission = await Notifications.requestPermissionsAsync();
    if (!permission.granted) return 'Off. Allow notifications for Winktower in the Settings app.';
    const projectId = Constants.expoConfig?.extra?.eas?.projectId ?? Constants.easConfig?.projectId;
    if (!projectId) return 'Off: this build has no EAS project id (run `eas init`, then rebuild).';
    const missed = await setPushToken((await Notifications.getExpoPushTokenAsync({ projectId })).data);
    return missed.length ? `On, except for ${missed.join(', ')}: it couldn’t be reached. Tried again when the app opens.` : 'On';
  } catch (e) {
    return `Off: ${(e as Error).message}`;
  }
}
