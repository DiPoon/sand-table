// A network of its own for one browser: everything between it and the server goes through here, to be delayed, held back or cut.
import { type AddressInfo, connect, createServer, type Server, type Socket } from "node:net";
import { fromBinary } from "@bufbuild/protobuf";
import { ClientMessageSchema } from "../src/gen/sandtable/v1/sandtable_pb";
import { address } from "./ports";

/** Reads what a browser says on a WebSocket: each binary message, whole. Anything before the upgrade is no concern of it. */
function reader(message: (data: Buffer) => void): (data: Buffer) => void {
  let rest: Buffer = Buffer.alloc(0);
  let upgraded = false;
  return (data) => {
    rest = Buffer.concat([rest, data]);
    if (!upgraded) {
      const end = rest.indexOf("\r\n\r\n");
      if (end < 0) return;
      upgraded = /^upgrade: *websocket/im.test(rest.subarray(0, end).toString("latin1"));
      rest = rest.subarray(end + 4);
      if (!upgraded) return;
    }
    while (rest.length >= 2) {
      let [at, size] = [2, rest[1] & 0x7f];
      if (rest.length < at + 8) return;
      if (size === 126) [at, size] = [4, rest.readUInt16BE(2)];
      else if (size === 127) [at, size] = [10, Number(rest.readBigUInt64BE(2))];
      if (rest.length < at + 4 + size) return;
      const mask = rest.subarray(at, at + 4);
      const body = Buffer.from(rest.subarray(at + 4, at + 4 + size));
      for (let i = 0; i < size; i++) body[i] ^= mask[i % 4];
      if ((rest[0] & 0x0f) === 2) message(body);
      rest = rest.subarray(at + 4 + size);
    }
  };
}

/** What comes in on `from` goes out on `to`, in turn: `delay` ms later, or not until it is let through. */
class Way {
  private readonly queue: { data: Buffer; due: number }[] = [];
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(from: Socket, private readonly to: Socket, private readonly state: { delay: number; held: boolean }) {
    from.on("data", (data) => {
      this.queue.push({ data, due: Date.now() + state.delay });
      this.pass();
    });
  }

  pass() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    if (this.state.held) return;
    for (let next = this.queue[0]; next; next = this.queue[0]) {
      const wait = next.due - Date.now();
      if (wait > 0) {
        this.timer = setTimeout(() => this.pass(), wait);
        return;
      }
      this.queue.shift();
      if (this.to.writable) this.to.write(next.data);
    }
  }

  drop() {
    if (this.timer) clearTimeout(this.timer);
    this.queue.length = 0;
  }
}

export class Relay {
  /** To the server, and back to the browser. */
  private readonly up = { delay: 0, held: false };
  private readonly down = { delay: 0, held: false };
  private readonly lines = new Set<{ ends: [Socket, Socket]; ways: [Way, Way]; end: () => void }>();

  /** When the browser gave the server its plans to keep, one after the other. */
  readonly kept: number[] = [];
  /** The last province of every march that the browser gave the server, by division: the last march of each. */
  readonly marches = new Map<number, number>();

  private constructor(private readonly server: Server, readonly url: string) {}

  /** Stands before the server at that port. */
  static async open(port: number): Promise<Relay> {
    const server = createServer();
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const relay = new Relay(server, address((server.address() as AddressInfo).port));
    server.on("connection", (near) => relay.join(near, connect(port, "127.0.0.1")));
    return relay;
  }

  private join(near: Socket, far: Socket) {
    const ends: [Socket, Socket] = [near, far];
    near.on("data", reader((data) => {
      const { msg } = fromBinary(ClientMessageSchema, data);
      if (msg.case === "keepPlans") this.kept.push(Date.now());
      const cmd = msg.case === "command" ? msg.value.cmd : undefined;
      if (cmd?.case === "marchDivision") this.marches.set(cmd.value.divisionId, cmd.value.path.at(-1)!);
    }));
    const ways: [Way, Way] = [new Way(near, far, this.up), new Way(far, near, this.down)];
    const line = {
      ends,
      ways,
      end: () => {
        this.lines.delete(line);
        for (const way of ways) way.drop();
        for (const socket of ends) socket.destroy();
      },
    };
    this.lines.add(line);
    for (const socket of ends) {
      socket.on("error", () => {}); // "close" follows
      // Held back, neither end hears that the other has gone.
      socket.on("close", () => { if (!this.up.held && !this.down.held) line.end(); });
    }
  }

  /** What the browser sends from now on gets there this much later. */
  delayUp(ms: number) {
    this.up.delay = ms;
  }

  /** What the browser sends waits here, while it still hears the server. */
  holdUp() {
    this.up.held = true;
  }

  /** The browser hears nothing from now on, while what it sends still gets there. */
  holdDown() {
    this.down.held = true;
  }

  /** Nothing gets through either way, and no connection closes: as when the network goes without a word. */
  hold() {
    this.up.held = this.down.held = true;
  }

  /** Lets everything through again, and what waited. */
  release() {
    this.up.held = this.down.held = false;
    for (const { ends, ways, end } of this.lines) {
      for (const way of ways) way.pass();
      if (ends.some((socket) => socket.destroyed)) end();
    }
  }

  /** Closes every connection. What waited never arrives; what comes after this goes through. */
  cut() {
    this.up.held = this.down.held = false;
    for (const { end } of this.lines) end();
  }

  close() {
    this.cut();
    this.server.close();
  }
}
