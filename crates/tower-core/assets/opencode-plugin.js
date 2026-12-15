// Agent Tower: answer OpenCode permission requests from the menu bar (OpenCode 2.x plugin).
// Installed by Agent Tower (Settings → Agents); delete this file to remove it.
// If Agent Tower isn't running, OpenCode asks as usual.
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

export default {
  id: "agent-tower",
  async setup(ctx) {
    await ctx.permission.hook("evaluate", async (event) => {
      // Only requests that would prompt the user; rules that already allow or deny are left alone.
      if (event.effect !== "ask") return;
      const { sessionID, agent, action, resources, metadata } = event;
      // Held open until answered in Agent Tower (it hands back after 590 s).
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
