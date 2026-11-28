"use strict";

const { spawn } = require("node:child_process");
const path = require("node:path");
const fs = require("node:fs");
const dns = require("node:dns");
const net = require("node:net");

const hostname = (process.env.FNF_TUNNEL_TEST_HOSTNAME || "").trim();
const tunnelName = (process.env.FNF_TUNNEL_TEST_TUNNEL_NAME || "").trim();
const cloudflaredConfig = path.resolve(
  process.env.FNF_TUNNEL_TEST_CLOUDFLARED_CONFIG ||
  path.join(__dirname, "cloudflared.yml")
);
const bundledCloudflared = path.join(__dirname, "cloudflared.exe");
const cloudflaredPath = (process.env.FNF_TUNNEL_TEST_CLOUDFLARED_PATH || "").trim() ||
  (fs.existsSync(bundledCloudflared) ? bundledCloudflared : "cloudflared");

if (!hostname || !tunnelName) {
  console.error(
    "Set FNF_TUNNEL_TEST_HOSTNAME and FNF_TUNNEL_TEST_TUNNEL_NAME before running this test."
  );
  process.exit(2);
}
if (!fs.existsSync(cloudflaredConfig)) {
  console.error("Cloudflare config file not found:", cloudflaredConfig);
  process.exit(2);
}

// Optional workaround for a stale local DNS cache. Supply comma-separated
// IPv4 records in FNF_TUNNEL_TEST_DNS_IPV4; otherwise use normal system DNS.
const dnsRecords = (process.env.FNF_TUNNEL_TEST_DNS_IPV4 || "")
  .split(",")
  .map(value => value.trim())
  .filter(value => net.isIP(value) === 4)
  .map(address => ({ address, family: 4 }));

if (dnsRecords.length > 0) {
  const originalLookup = dns.lookup.bind(dns);
  dns.lookup = (lookupHostname, options, callback) => {
    if (String(lookupHostname).toLowerCase() === hostname.toLowerCase()) {
      if (typeof options === "function") {
        callback = options;
        options = {};
      }
      if (options && options.all) return callback(null, dnsRecords);
      const record = dnsRecords[0];
      return callback(null, record.address, record.family);
    }
    return originalLookup(lookupHostname, options, callback);
  };
}

const { Client } = require("@colyseus/sdk");

const bridge = path.join(__dirname, "bridge.js");
const child = spawn(process.execPath, [bridge], {
  stdio: ["pipe", "pipe", "inherit"]
});

let pending = "";
let finished = false;
const timeout = setTimeout(
  () => fail(new Error("Public named-tunnel test timed out.")),
  45000
);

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
  child.stdin.write(JSON.stringify(command) + "\n");
}

function fail(error) {
  if (finished) return;
  finished = true;
  clearTimeout(timeout);
  console.error("TUNNEL_TEST_FAIL:", error?.stack || error);
  try { send({ cmd: "shutdown" }); } catch (_) {}
  const safetyKill = setTimeout(() => {
    try { child.kill(); } catch (_) {}
  }, 10000);
  safetyKill.unref();
}

const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

async function connectPublicGuest(invite) {
  const separator = invite.indexOf(";");
  const roomId = invite.slice(0, separator);
  const address = invite.slice(separator + 1);
  let lastError = null;

  for (let attempt = 1; attempt <= 6; attempt++) {
    const client = new Client(address);
    patchClientReservation(client);
    try {
      console.log("PUBLIC_GUEST_ATTEMPT:", attempt, address);
      const room = await client.joinById(roomId, { name: "CloudflareGuestTest" });
      const snapshot = await new Promise((resolve, reject) => {
        const timer = setTimeout(
          () => reject(new Error("No room snapshot received through Cloudflare.")),
          6000
        );
        room.onMessage("room:snapshot", value => {
          clearTimeout(timer);
          resolve(value);
        });
        room.send("room:sync");
      });

      if (!snapshot.players || snapshot.players.length !== 2) {
        throw new Error("Cloudflare guest joined but did not see both players.");
      }
      await room.leave();
      return { roomId, address, players: snapshot.players.length };
    } catch (error) {
      lastError = error;
      console.log("PUBLIC_GUEST_RETRY:", error?.message || String(error));
      try { await client.leaveAll(); } catch (_) {}
      if (attempt < 6) await delay(1800);
    }
  }

  throw lastError || new Error("Could not join public Cloudflare room.");
}

child.stdout.setEncoding("utf8");
child.stdout.on("data", chunk => {
  pending += chunk;
  const lines = pending.split(/\r?\n/);
  pending = lines.pop() || "";

  for (const line of lines) {
    if (!line.trim()) continue;
    let event;
    try { event = JSON.parse(line); } catch (_) { continue; }
    console.log("TUNNEL_EVENT:", event.type, event.address || event.message || "");

    if (event.type === "ready") {
      send({
        cmd: "host",
        name: "CloudflareNamedTunnelTest",
        port: 2567,
        tunnelMode: "custom",
        customUrl: hostname,
        tunnelName,
        cloudflaredConfig,
        cloudflaredPath
      });
    } else if (event.type === "hostReady" && !finished) {
      connectPublicGuest(event.invite).then(result => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        console.log(
          "TUNNEL_TEST_OK: Named tunnel connected, guest joined over WSS, and room state synced.",
          JSON.stringify(result)
        );
        send({ cmd: "shutdown" });
        const safetyKill = setTimeout(() => {
          try { child.kill(); } catch (_) {}
        }, 10000);
        safetyKill.unref();
      }).catch(fail);
    } else if (event.type === "error" || event.type === "roomError") {
      fail(new Error(event.message || "Bridge reported an error."));
    }
  }
});

child.on("error", fail);
child.on("exit", code => {
  if (!finished && code !== 0) {
    fail(new Error("Bridge exited before the public join completed: " + code));
  }
});
