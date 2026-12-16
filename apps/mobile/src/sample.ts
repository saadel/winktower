// A pretend Mac, for trying the app without one. In memory only: nothing is saved, sent or run.
import type { Approval, Decision, Session, Snapshot } from './api';

const session = (key: string, agent: Session['agent'], project: string, more: Partial<Session> = {}): Session => {
  const now = new Date().toISOString();
  return { key, agent, session_id: key, project, cwd: `/Users/sam/code/${project}`, state: 'needs_approval', last_tool: null, started_at: now, updated_at: now, ...more };
};

const approval = (of: Session, id: string, tool_name: string, summary: string, tool_input: unknown, always_label: string | null = null): Approval =>
  ({ id, session_key: of.key, agent: of.agent, project: of.project, tool_name, summary, tool_input, always_label, created_at: of.updated_at, suggestions: [] });

function start(): Snapshot {
  const web = session('sample-web', 'claude_code', 'saas-web');
  const api = session('sample-api', 'claude_code', 'api');
  const jobs = session('sample-jobs', 'codex', 'etl-jobs');
  const docs = session('sample-docs', 'opencode', 'docs-site', { state: 'working', last_tool: 'read' });
  const file_path = `${api.cwd}/src/session.ts`;
  const command = 'rm -rf node_modules && npm ci';
  return {
    sessions: [web, api, jobs, docs],
    approvals: [
      approval(web, 'sample-1', 'Bash', command, { command, description: 'Reinstall dependencies' }, 'Bash(npm ci) in this project'),
      approval(api, 'sample-2', 'Edit', `Edit ${file_path}`, {
        file_path,
        old_string: 'const MAX_AGE = 30 * DAY;',
        new_string: 'const MAX_AGE = 7 * DAY;\nconst ROTATE = true;',
      }, 'all edits for this session'),
      approval(jobs, 'sample-3', 'Bash', 'git push origin main', { command: 'git push origin main' }),
      approval(web, 'sample-4', 'AskUserQuestion', 'Which database should the new service use?', {
        questions: [{
          question: 'Which database should the new service use?',
          options: [
            { label: 'Postgres', description: 'Already running for the main app' },
            { label: 'SQLite', description: 'One file, no server' },
          ],
        }],
      }),
    ],
  };
}

let state = start();
let tell: ((s: Snapshot) => void) | undefined;

const set = (next: Snapshot) => {
  state = next;
  tell?.(next);
};

export const sampleState = () => state;
export const restartSample = () => set(start());

/** Like the Mac's event stream: every change, until `signal` ends it. */
export const watchSample = (onSnapshot: (s: Snapshot) => void, signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    tell = onSnapshot;
    signal.addEventListener('abort', () => {
      if (tell === onSnapshot) tell = undefined;
      resolve();
    });
  });

function reply(d: Decision): string {
  switch (d.behavior) {
    case 'deny': return d.message ? `Understood: “${d.message}”.` : 'Understood, I won’t do that.';
    case 'answer': return `Going with ${Object.values(d.answers).join(', ')}.`;
    case 'ask': return 'I’ll ask you on the Mac instead.';
    default: return 'Thanks, that’s done.';
  }
}

/** Answer a request; its agent works for a moment, then says what it heard. */
export function decideSample(id: string, decision: Decision): 'sent' | 'gone' {
  const answered = state.approvals.find((a) => a.id === id);
  if (!answered) return 'gone';
  const change = (more: Partial<Session>) => {
    const approvals = state.approvals.filter((a) => a !== answered);
    const asking = approvals.some((a) => a.session_key === answered.session_key);
    const next = { ...more, ...(asking && { state: 'needs_approval' as const }), updated_at: new Date().toISOString() };
    set({ approvals, sessions: state.sessions.map((s) => (s.key === answered.session_key ? { ...s, ...next } : s)) });
  };
  change({ state: 'working', last_tool: answered.tool_name });
  const { started_at } = state.sessions[0];
  setTimeout(() => {
    // Not if the samples were started over meanwhile.
    if (state.sessions[0].started_at === started_at) change({ state: 'waiting_for_input', last_message: reply(decision) });
  }, 2500);
  return 'sent';
}
