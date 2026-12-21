# Winktower: answer Hermes permission requests from the menu bar, and see when it finishes.
# Installed by Winktower (Settings → Agents); delete this folder to remove it.
# If Winktower isn't running, Hermes continues as usual.
# Tip: set `plugins: { hook_callback_timeout: 600 }` in ~/.hermes/config.yaml for the full 10 min wait.
import json
import os
import urllib.request

URL = "http://127.0.0.1:47821/hooks/hermes"
APPROVAL_TOOLS = frozenset({"terminal", "write_file", "patch", "edit_file", "execute_code"})


def _post(body, timeout=2):
    data = json.dumps(body, default=str).encode("utf-8")
    req = urllib.request.Request(
        URL,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8") or "{}")
    except Exception:
        return None


def _base(event, kwargs):
    return {
        "hook_event_name": event,
        "session_id": str(kwargs.get("session_id") or kwargs.get("task_id") or "default"),
        "cwd": kwargs.get("cwd") or os.getcwd(),
    }


def _needs_approval(tool_name):
    return tool_name in APPROVAL_TOOLS or (tool_name or "").startswith("mcp_")


def _approval_timeout():
    # Hermes bounds pre_tool_call with plugins.hook_callback_timeout (default 30s, fail-closed on
    # overrun). Leave 2s headroom so an unanswered prompt hands back cleanly instead of blocking.
    # Reads config.yaml directly to avoid importing private Hermes internals.
    home = os.environ.get("HERMES_HOME") or os.path.join(os.path.expanduser("~"), ".hermes")
    cfg = os.path.join(home, "config.yaml")
    try:
        in_plugins = False
        with open(cfg, "r", encoding="utf-8") as f:
            for line in f:
                stripped = line.strip()
                if not stripped or stripped.startswith("#"):
                    continue
                if not line[0].isspace():
                    in_plugins = stripped.split(":", 1)[0].strip() == "plugins"
                elif in_plugins and stripped.startswith("hook_callback_timeout:"):
                    val = float(stripped.split(":", 1)[1].split("#", 1)[0].strip())
                    if val <= 0:
                        return 600.0
                    return max(1.0, min(val, 600.0) - 2.0)
    except Exception:
        pass
    return 28.0


def _on_session_open(**kwargs):
    _post(_base("on_session_open", kwargs))


def _on_session_start(**kwargs):
    _post(_base("on_session_start", kwargs))


def _pre_llm_call(**kwargs):
    _post(_base("pre_llm_call", kwargs))


def _post_llm_call(**kwargs):
    body = _base("post_llm_call", kwargs)
    msg = kwargs.get("assistant_response")
    if isinstance(msg, str) and msg.strip():
        body["message"] = msg
    _post(body)


def _on_session_end(**kwargs):
    # In Hermes, on_session_end fires at the end of every turn. post_llm_call already reports
    # normal completions with the assistant's reply; forward interrupted/failed turns here.
    if kwargs.get("interrupted") or kwargs.get("failed"):
        body = _base("on_session_end", kwargs)
        body["interrupted"] = bool(kwargs.get("interrupted"))
        body["failed"] = bool(kwargs.get("failed"))
        _post(body)


def _on_session_finalize(**kwargs):
    _post(_base("on_session_finalize", kwargs))


def _on_session_delete(**kwargs):
    _post(_base("on_session_delete", kwargs))


def _pre_tool_call(tool_name="", args=None, **kwargs):
    if not _needs_approval(tool_name):
        return None
    body = _base("pre_tool_call", kwargs)
    body["tool_name"] = tool_name
    body["tool_input"] = args if isinstance(args, dict) else {}
    res = _post(body, timeout=_approval_timeout())
    if isinstance(res, dict) and res.get("action") == "block":
        return {"action": "block", "message": res.get("message") or "Denied from Winktower"}
    return None


def _post_tool_call(tool_name="", **kwargs):
    body = _base("post_tool_call", kwargs)
    body["tool_name"] = tool_name
    _post(body)


def register(ctx):
    ctx.register_hook("on_session_open", _on_session_open)
    ctx.register_hook("on_session_start", _on_session_start)
    ctx.register_hook("pre_llm_call", _pre_llm_call)
    ctx.register_hook("post_llm_call", _post_llm_call)
    ctx.register_hook("on_session_end", _on_session_end)
    ctx.register_hook("on_session_finalize", _on_session_finalize)
    ctx.register_hook("on_session_delete", _on_session_delete)
    ctx.register_hook("pre_tool_call", _pre_tool_call)
    ctx.register_hook("post_tool_call", _post_tool_call)
