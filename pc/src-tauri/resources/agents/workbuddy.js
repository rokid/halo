(() => {
  // WorkBuddy native agent adapter — probed & verified against live DOM (CDP port 9225)
  // input_mode: key_events (no send button) | reply: multi-block merge, process rows excluded
  const id = "workbuddy";
  const q = (s) => s ? document.querySelector(s) : null;
  const qa = (s, root) => s ? Array.from((root || document).querySelectorAll(s)) : [];

  const READY  = '[role="textbox"][contenteditable="true"]';
  const AGENT  = '.cr-agent';
  const REPLY  = '[data-markdown-content="true"], .cr-markdown';
  const EXCLUDE = '.cr-process-row, .cr-collapse, [class*="thinking"], [class*="tool-"], [role="textbox"], .cr-input-box, .cr-input-container';

  const adapter = {
    schema: 1,
    id,
    probe() {
      const available = !!q(READY);
      return { available, reason: available ? '' : '页面未找到输入框' };
    },
    waitReady() { return !!q(READY); },
    readReply() {
      const agents = qa(AGENT).filter(e => !e.closest('[role="textbox"]'));
      const scope = agents.length ? agents[agents.length - 1] : null;
      if (!scope) return '';
      const nodes = qa(REPLY, scope).filter(e => !e.closest(EXCLUDE));
      const texts = nodes
        .map(e => (e.innerText || e.textContent || '').trim())
        .filter(Boolean);
      return texts.join('\n\n');
    },
    focus() {
      const el = q(READY);
      if (!el) return false;
      el.focus();
      return true;
    },
    send(text) {
      // key_events 模式：Rust 侧用 CDP 键盘事件输入并回车，JS 只需聚焦输入框
      const el = q(READY);
      if (!el) return false;
      el.focus();
      return true;
    },
    interrupt() { return false; }
  };
  globalThis.RokidAgents = globalThis.RokidAgents || {};
  globalThis.RokidAgents[id] = adapter;
  return { schema: 1, id, available: adapter.probe().available };
})()