// Winktower: answer OpenCode permission requests from the menu bar, and see when it finishes
// (OpenCode 2.x plugin).
// Installed by Winktower (Settings → Agents); delete this file to remove it.
// If Winktower isn't running, OpenCode asks as usual.
const URL = "http://127.0.0.1:47821/hooks/opencode";

async function post(body, ms) {
  try {
    const res = await fetch(URL, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(ms),
    });
    return await res.json();
  } catch {
    return null;
  }
}

// Tell Winktower when a turn starts and ends. Every project's copy of this plugin sees every
// session's events, so each reports only its own.
async function watch(ctx) {
  const cwd = ctx.location.directory;
  const turns = new Map(); // session id -> { child, text }
  const tell = (name, sessionID, message) => post({ hook_event_name: `session.${name}`, cwd, sessionID, message }, 2_000);
  for await (const { type, data } of ctx.event.subscribe()) {
    const id = data?.sessionID;
    if (type === "session.execution.started") {
      const session = await ctx.session.get({ sessionID: id }).catch(() => null);
      if (session?.location.directory !== cwd) continue;
      turns.set(id, { child: !!session.parentID });
      if (!session.parentID) await tell("started", id);
      continue;
    }
    const turn = turns.get(id);
    if (!turn) continue;
    if (type === "session.text.ended") turn.text = data.text;
    const end = /^session\.execution\.(succeeded|failed|interrupted)$/.exec(type)?.[1];
    if (!end) continue;
    turns.delete(id);
    // A subagent's end is not news, nor is a turn the user stopped: just drop the row.
    if (turn.child || end === "interrupted") await tell("ended", id);
    else await tell("finished", id, data.error?.message ?? turn.text);
  }
}

export default {
  id: "agent-tower",
  async setup(ctx) {
    watch(ctx).catch(() => {});
    await ctx.permission.hook("evaluate", async (event) => {
      // Only requests that would prompt the user; rules that already allow or deny are left alone.
      if (event.effect !== "ask") return;
      const { sessionID, agent, action, resources, metadata } = event;
      // Held open until answered in Winktower (it hands back after 590 s).
      const res = await post(
        { hook_event_name: "permission.evaluate", cwd: ctx.location.directory, permission: { sessionID, agent, action, resources, metadata } },
        600_000,
      );
      const decision = res?.decision;
      if (decision?.behavior === "allow" || decision?.behavior === "deny") {
        event.effect = decision.behavior;
        if (decision.message) event.message = decision.message;
      }
    });
  },
};
