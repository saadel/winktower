import { Alert } from 'react-native';

import { Approval, decide, Decision } from './api';
import { passGate } from './gate';
import { wink } from './Robot';
import { cheer } from './ui';

/** Unlock, then answer. `kept`: not sent, so the request is still waiting. */
export async function answerRequest(a: Approval, decision: Decision): Promise<'sent' | 'gone' | 'kept'> {
  try {
    // Every answer goes through the lock, deny and hand-back included.
    if (!(await passGate('Answer this request'))) return 'kept';
    const result = await decide(a, decision);
    if (result === 'gone') Alert.alert('No longer waiting', 'It was answered before your reply arrived.');
    else {
      cheer();
      wink();
    }
    return result;
  } catch (e) {
    Alert.alert('Not sent', `${(e as Error).message}\n\nThe request is still waiting.`);
    return 'kept';
  }
}
