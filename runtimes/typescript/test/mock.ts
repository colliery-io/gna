// Run the `gna-mock` binary for a test, and read its events.

import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

// build-test/test/mock.js → the repository root.
const ROOT = resolve(fileURLToPath(import.meta.url), "../../../../..");
export const CHAT = join(ROOT, "corpus/asyncapi-rust/chat_api.json");

export type Event = Record<string, any>;

export class Mock {
  readonly events: Event[] = [];
  url = "";
  private process: ChildProcess | null = null;

  static async start(script: object = {}, document = CHAT): Promise<Mock> {
    const mock = new Mock();
    const dir = mkdtempSync(join(tmpdir(), "gna-mock-"));
    const file = join(dir, "script.json");
    writeFileSync(file, JSON.stringify(script));
    const binary = process.env.GNA_MOCK ?? join(ROOT, "target/debug/gna-mock");
    const child = spawn(binary, [document, "--script", file], { stdio: ["ignore", "pipe", "inherit"] });
    mock.process = child;
    const lines = createInterface({ input: child.stdout! });
    await new Promise<void>((done) => {
      lines.on("line", (line) => {
        if (line.startsWith("listening ")) {
          mock.url = line.slice("listening ".length);
          done();
        } else {
          mock.events.push(JSON.parse(line));
        }
      });
    });
    return mock;
  }

  channelUrl(path = "ws/chat"): string {
    return `${this.url}/${path}`;
  }

  async waitFor(done: (events: Event[]) => boolean, timeout = 5000): Promise<boolean> {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (done(this.events)) return true;
      await new Promise((r) => setTimeout(r, 10));
    }
    return done(this.events);
  }

  stop(): void {
    this.process?.kill();
  }
}

export const connections = (events: Event[]) => events.filter((e) => e.event === "connected").length;
export const received = (events: Event[]) => events.filter((e) => e.event === "received").map((e) => e.message);
