(() => {
  const id = "qoder";
  const q = (s) => s ? document.querySelector(s) : null;
  const qa = (s, root) => s ? Array.from((root || document).querySelectorAll(s)) : [];
  let placeholder = null;
  try { placeholder = new RegExp("^(思考中|准备中|正在思考|处理中|工作中|生成中|加载中)$"); } catch (_) {}
  const adapter = {
    schema: 1,
    id,
    probe() {
      const available = !!q("[role=\"textbox\"][contenteditable=\"true\"]");
      return { available, reason: available ? '' : '页面未找到 ready 元素' };
    },
    waitReady() { return !!q("[role=\"textbox\"][contenteditable=\"true\"]"); },
    readReply() {
      const scope = document;
      if (!scope) return '';
      if (false && !(scope.innerText || '').includes("")) return '';
      const nodes = qa("article[class*=\"response\"] .markdown-presentation", scope)
        .filter(e => !e.closest('[role="textbox"]'));
      const node = nodes[nodes.length - 1];
      const text = node ? (node.innerText || '').trim() : '';
      if (placeholder && placeholder.test(text)) return '';
      return text;
    },
    focus() {
      const el = q("[role=\"textbox\"][contenteditable=\"true\"]");
      if (!el) return false;
      el.focus();
      return true;
    },
    send(text) {
      const el = q("[role=\"textbox\"][contenteditable=\"true\"]");
      if (!el) return 'NO_COMPOSER';
      el.focus();
      el.innerText = text;
      el.dispatchEvent(new InputEvent('input', {
        bubbles: true, inputType: 'insertText', data: text
      }));
      const btn = q("button[aria-label=\"发送消息\"]");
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