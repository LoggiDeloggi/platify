// Única porta para o Rust (dev/API.md). Requer withGlobalTauri; no dev server quem define window.__TAURI__ é o mock.
const t = () => window.__TAURI__;

export const call = (cmd, args = {}) => t().core.invoke(cmd, args);
export const listen = (event, fn) => t().event.listen(event, ({ payload }) => fn(payload));
