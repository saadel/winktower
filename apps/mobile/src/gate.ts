// Face ID / Touch ID / passcode before any answer leaves the phone. On unless switched off.
import * as LocalAuthentication from 'expo-local-authentication';
import * as SecureStore from 'expo-secure-store';
import { Alert } from 'react-native';

import { isSample } from './api';

const KEY = 'gate';

export const gateEnabled = async () => (await SecureStore.getItemAsync(KEY)) !== 'off';

async function authenticate(promptMessage: string): Promise<boolean> {
  // Fail closed: with no passcode there is nothing to check against.
  if ((await LocalAuthentication.getEnrolledLevelAsync()) === LocalAuthentication.SecurityLevel.NONE) {
    Alert.alert('No screen lock', 'Set a passcode on this phone to answer requests.');
    return false;
  }
  return (await LocalAuthentication.authenticateAsync({ promptMessage })).success;
}

export async function passGate(promptMessage: string): Promise<boolean> {
  // Samples run nothing, so a phone with no passcode can still try them.
  if (isSample() && (await LocalAuthentication.getEnrolledLevelAsync()) === LocalAuthentication.SecurityLevel.NONE) return true;
  return (await gateEnabled()) ? authenticate(promptMessage) : true;
}

/** Turning the gate off needs the gate. Returns the setting now in force. */
export async function setGate(on: boolean): Promise<boolean> {
  if (!on && !(await authenticate('Turn off the lock on approvals'))) return true;
  await SecureStore.setItemAsync(KEY, on ? 'on' : 'off');
  return on;
}
