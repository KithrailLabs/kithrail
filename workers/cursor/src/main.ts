// Versioned, single-run stdio adapter. A credential stays in this process and
// travels only to the provider's own SDK. Never relay SDK exceptions to stdout.
import { Agent, Cursor } from "@cursor/sdk";
import { createInterface } from "node:readline";
import { browserLogin, failureCode, perform } from "./turn.js";

const emit = (data: unknown) => process.stdout.write(JSON.stringify(data) + "\n");
async function main() {
  if (process.argv[2] === "--probe") {
    if (typeof Agent.create !== "function") throw new Error("SDK unavailable");
    emit({ version: 1, sdk: "@cursor/sdk", tools: [] });
    return;
  }
  if (process.argv[2] === "--probe-login") {
    if (typeof Cursor.auth?.login !== "function" || typeof Cursor.me !== "function") throw new Error();
    emit({ version:1, login:"browser", store:false });
    return;
  }
  const login = process.argv[2] === "--browser-login";
  // The login reply is exclusively for the native owner process's pipe.
  if (login && (process.stdin.isTTY || process.stdout.isTTY)) throw new Error();
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  const controller = new AbortController();
  // The owner of the sole request keeps this pipe open while work is
  // authorized. EOF also covers a daemon crash or revoked assignment.
  const stop = () => controller.abort();
  lines.once("close", stop);
  try {
    const { value } = await lines[Symbol.asyncIterator]().next();
    if (login) await browserLogin(value, Cursor, emit, controller.signal);
    else await perform(value, { Agent, Cursor }, emit, controller.signal);
  } finally {
    lines.off("close", stop);
    lines.close();
    process.stdin.pause();
  }
}
main().catch((error: unknown) => {
  const code = failureCode(error);
  process.exitCode = code;
  emit({ error: code });
});
