// Friends without a browser: they ask to lead a nation together and stay connected. For checks that need several at once.

import { readFileSync } from "node:fs";
import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import type { Page } from "@playwright/test";
import { ClientMessageSchema, ServerMessageSchema } from "../src/gen/sandtable/v1/sandtable_pb";

// Read, not imported: net.ts brings the staff along, which is for the browser.
const PROTOCOL_VERSION = Number(/PROTOCOL_VERSION = (\d+)/.exec(readFileSync(new URL("../src/net.ts", import.meta.url), "utf8"))![1]);

export interface Friend {
  name: string;
  /** Of their own will: nobody waits for them. */
  leave(): void;
}

/** They ask for the nation that `host` deals out, one after the other, and `host` lets each in. `server`: its address. */
export async function letIn(host: Page, server: string, faction: string, names: readonly string[]): Promise<Friend[]> {
  const friends: Friend[] = [];
  for (const name of names) {
    const ws = new WebSocket(`${server.replace(/^http/, "ws")}/ws`);
    ws.binaryType = "arraybuffer";
    const say = (msg: MessageInitShape<typeof ClientMessageSchema>["msg"]) => ws.send(toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg })) as Uint8Array<ArrayBuffer>);
    const seated = new Promise<void>((done, failed) => {
      ws.onopen = () => say({ case: "hello", value: { protocolVersion: PROTOCOL_VERSION, matchId: "default", faction, playerName: name, beside: true } });
      ws.onmessage = ({ data }) => {
        const { msg } = fromBinary(ServerMessageSchema, new Uint8Array(data as ArrayBuffer));
        if (msg.case === "welcome") done();
        if (msg.case === "error" && msg.value.fatal) failed(new Error(`${name}: ${msg.value.message}`));
      };
      ws.onerror = () => failed(new Error(`${name}: no connection`));
    });
    await host.locator(".party-row:visible", { hasText: name }).getByRole("button", { name: "함께 맡기", exact: true }).click();
    await seated;
    friends.push({ name, leave: () => say({ case: "leaveMatch", value: {} }) });
  }
  return friends;
}
