"use strict";

const net = require("node:net");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { Client } = require("@colyseus/sdk");

const originPattern = new RegExp(
  "(service:\\s*['\\x22]?https?://(?:127\\.0\\.0\\.1|localhost):)2567(?=\\s|['\\x22]|$)",
  "gi"
);
for (const line of [
  "service: http://127.0.0.1:2567",
  'service: "http://127.0.0.1:2567"',
  "service: 'http://localhost:2567'"
]) {
  originPattern.lastIndex = 0;
  if (!originPattern.test(line)) throw new Error("Custom origin pattern did not match: " + line);
}

const bridgePath = path.join(__dirname, "bridge.js");
const blocker = net.createServer();
let child = null;
let pending = "";
let occupiedPort = 0;
let fallbackPort = 0;
let gotFallback = false;
let finished = false;

function patchClientReservation(client) {
  const original = client.consumeSeatReservation.bind(client);
  client.consumeSeatReservation = async (reservation, ...args) => {
    if (reservation && !reservation.room && reservation.roomId && reservation.name) {
      reservation = {
        ...reservation,
        room: {
          name: reservation.name,
          roomId: reservation.roomId,
          processId: reservation.processId,
          publicAddress: reservation.publicAddress
        }
      };
    }
    return original(reservation, ...args);
  };
}

function send(command) {
  if (child && child.stdin.writable) {
    child.stdin.write(JSON.stringify(command) + "\n");
  }
}

function closeBlocker() {
  try { blocker.close(); } catch (_) {}
}

function fail(error) {
  if (finished) return;
  finished = true;
  clearTimeout(timeout);
  console.error("PORT_CONFLICT_SELFTEST_FAIL:", error?.stack || error);
  closeBlocker();
  try { child?.kill(); } catch (_) {}
  process.exitCode = 1;
}

async function succeed(invite, guest) {
  if (finished) return;
  finished = true;
  clearTimeout(timeout);
  console.log(
    "PORT_CONFLICT_SELFTEST_OK: occupied port " + occupiedPort +
    " fell back to " + fallbackPort + "; host and guest connected on the fallback port."
  );
  try { await guest.leave(); } catch (_) {}
  send({ cmd: "shutdown" });
  closeBlocker();
  const safetyKill = setTimeout(() => {
    try { child?.kill(); } catch (_) {}
  }, 2500);
  safetyKill.unref();
  process.exitCode = 0;
}

const timeout = setTimeout(() => fail(new Error("Port conflict self-test timed out.")), 20000);

async function main() {
  await new Promise((resolve, reject) => {
    blocker.once("error", reject);
    blocker.listen(0, "127.0.0.1", resolve);
  });
  occupiedPort = blocker.address().port;

  child = spawn(process.execPath, [bridgePath], {
    cwd: __dirname,
    stdio: ["pipe", "pipe", "inherit"]
  });
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", async (chunk) => {
    pending += chunk;
    const lines = pending.split(/\r?\n/);
    pending = lines.pop() || "";
    for (const line of lines) {
      if (!line.trim()) continue;
      let event;
      try { event = JSON.parse(line); } catch (_) { continue; }
      try {
        if (event.type === "ready") {
          send({ cmd: "host", name: "PortFallbackHost", port: occupiedPort, localOnly: true });
        } else if (event.type === "portFallback") {
          gotFallback = true;
          fallbackPort = Number(event.port) || 0;
          if (!fallbackPort || fallbackPort === occupiedPort) {
            throw new Error("Bridge did not choose a different fallback port.");
          }
        } else if (event.type === "hostReady") {
          if (!gotFallback) throw new Error("Bridge did not report the port fallback.");
          const [roomId, address] = String(event.invite || "").split(";");
          if (!roomId || !address.includes(":" + fallbackPort)) {
            throw new Error("Host invite does not use the fallback port: " + event.invite);
          }
          const remote = new Client(address);
          patchClientReservation(remote);
          const guest = await remote.joinById(roomId, { name: "PortFallbackGuest" });
          await succeed(event.invite, guest);
        } else if (event.type === "error" || event.type === "roomError") {
          throw new Error(event.message || "Bridge returned an error.");
        }
      } catch (error) {
        fail(error);
      }
    }
  });
  child.on("error", fail);
  child.on("exit", (code) => {
    if (!finished && code !== 0) fail(new Error("Bridge exited with code " + code));
  });
}

main().catch(fail);
