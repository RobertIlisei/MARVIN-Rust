// The SDK as the original imports it, with `query` answered by a made-up model
// that says one line and calls no tool. No program is started.
export * from "sdk:real";

export const calls = (globalThis.marvinWakeCalls ??= []);

export function query({ prompt, options }) {
  calls.push({ prompt, options });
  const session_id = "sdk-wake-1";
  const usage = { input_tokens: 10, cache_creation_input_tokens: 0, cache_read_input_tokens: 0, output_tokens: 5 };
  return (async function* () {
    yield { type: "system", subtype: "init", session_id };
    yield { type: "assistant", session_id, message: { usage, content: [{ type: "text", text: "Nothing." }] } };
    yield { type: "result", subtype: "success", is_error: false, total_cost_usd: 0.001, usage, session_id };
  })();
}
