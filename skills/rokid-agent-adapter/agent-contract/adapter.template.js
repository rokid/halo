(() => {
  const id = __ID__;
  const q = (s) => s ? document.querySelector(s) : null;
  const qa = (s, root) => s ? Array.from((root || document).querySelectorAll(s)) : [];
  let placeholder = null;
  try { placeholder = __PLACEHOLDER__; } catch (_) {}
  const adapter = {
    schema: 1,
    id,
    probe() {
      const available = !!q(__READY__);
      return { available, reason: available ? '' : '页面未找到 ready 元素' };
    },
    waitReady() { return !!q(__READY__); },
    readReply() {
      const scope = __SCOPE__;
      if (!scope) return '';
      if (__COMPLETION__ && !(scope.innerText || '').includes(__COMPLETION_MARKER__)) return '';
      const nodes = qa(__REPLY__, scope)
        .filter(e => !e.closest('[role="textbox"]'));
      const node = nodes[nodes.length - 1];
      const text = node ? (node.innerText || '').trim() : '';
      if (placeholder && placeholder.test(text)) return '';
      return text;
    },
    focus() {
      const el = q(__FOCUS__);
      if (!el) return false;
      el.focus();
      return true;
    },
    send(text) {
      const el = q(__COMPOSER__);
      if (!el) return 'NO_COMPOSER';
      el.focus();
      el.innerText = text;
      el.dispatchEvent(new InputEvent('input', {
        bubbles: true, inputType: 'insertText', data: text
      }));
      const btn = q(__SEND_BUTTON__);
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