(() => {
  const id = "codex";
  const q = (s) => s ? document.querySelector(s) : null;
  const qa = (s, root) => s ? Array.from((root || document).querySelectorAll(s)) : [];
  let placeholder = null;
  try { placeholder = null; } catch (_) {}
  const adapter = {
    schema: 1,
    id,
    probe() {
      const available = !!q("[role=\"textbox\"][contenteditable=\"true\"], [contenteditable=\"true\"]");
      return { available, reason: available ? '' : '页面未找到 ready 元素' };
    },
    waitReady() { return !!q("[role=\"textbox\"][contenteditable=\"true\"], [contenteditable=\"true\"]"); },
    readReply() {
      const scope = document;
      if (!scope) return '';
      if (false && !(scope.innerText || '').includes("")) return '';
      const nodes = qa("[data-markdown-text-style=\"assistant-message\"]", scope)
        .filter(e => !e.closest('[role="textbox"]'));
      const node = nodes[nodes.length - 1];
      const text = node ? (node.innerText || '').trim() : '';
      if (placeholder && placeholder.test(text)) return '';
      return text;
    },
    focus() {
      const el = q("[role=\"textbox\"][contenteditable=\"true\"], [contenteditable=\"true\"]");
      if (!el) return false;
      el.focus();
      return true;
    },
    send(text) {
      const el = q("[role=\"textbox\"][contenteditable=\"true\"], [contenteditable=\"true\"]");
      if (!el) return 'NO_COMPOSER';
      el.focus();
      el.innerText = text;
      el.dispatchEvent(new InputEvent('input', {
        bubbles: true, inputType: 'insertText', data: text
      }));
      const btn = q("");
      if (!btn) return 'NO_SEND_BUTTON';
      if (btn.disabled) btn.dispatchEvent(new Event('input', { bubbles: true }));
      if (btn.disabled) return 'SEND_DISABLED';
      btn.click();
      return 'OK';
    },
    interrupt() { return false; }
  };
  globalThis.RokidAgents = globalThis.RokidAgents || {};
  globalThis.RokidAgents[id] = adapter;
  return { schema: 1, id, available: adapter.probe().available };
})()