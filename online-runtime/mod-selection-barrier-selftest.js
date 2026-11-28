"use strict";
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const path = require("node:path");
const { Client } = require("@colyseus/sdk");

const child = spawn(process.execPath, [path.join(__dirname, "bridge.js")], {
  cwd: __dirname,
  stdio: ["pipe", "pipe", "inherit"]
});
let buffer = "";
let invite = null;
let guest = null;
let transferStarted = false;
let guestHiddenSong = false;
let hostSawPendingSong = false;
let readyRejected = false;
let guestReadyAttempted = false;
let installSent = false;
let guestSongReleased = false;
let hostReadySent = false;
let guestReadySent = false;
let startSent = false;
let hostStarted = false;
let guestStarted = false;
let finished = false;

const transferId = "aabbccddeeff00112233445566778899";
const folder = "Fake Mod";

function send(command) {
  child.stdin.write(JSON.stringify(command) + "\n");
}
function finish(error) {
  if (finished) return;
  finished = true;
  clearTimeout(timeout);
  if (error) {
    console.error("MOD_SELECTION_BARRIER_FAIL:", error?.stack || error);
    process.exitCode = 1;
  } else {
    console.log("MOD_SELECTION_BARRIER_OK: host selected and kept its instrumental while transmitting; guest could not see the song or READY before install; song was released after modInstalled.");
  }
  Promise.resolve(guest?.leave()).finally(() => {
    try { send({ cmd: "shutdown" }); } catch (_) {}
    const safety = setTimeout(() => { try { child.kill(); } catch (_) {} }, 3000);
    safety.unref();
  });
}
const timeout = setTimeout(() => finish(new Error("Mod selection barrier timed out.")), 30000);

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

function maybeStart() {
  if (finished || !guestSongReleased || !hostReadySent || !guestReadySent || startSent) return;
  startSent = true;
  send({ cmd: "start" });
}
function maybeFinish() {
  if (hostStarted && guestStarted) finish();
}

child.stdout.setEncoding("utf8");
child.stdout.on("data", async chunk => {
  buffer += chunk;
  const lines = buffer.split(/\r?\n/);
  buffer = lines.pop() || "";
  for (const line of lines) {
    if (!line.trim()) continue;
    let event;
    try { event = JSON.parse(line); } catch (_) { continue; }
    try {
      if (event.type === "ready") {
        send({ cmd: "host", name: "ModBarrierHost", port: 27659, localOnly: true });
      } else if (event.type === "hostReady" && !invite) {
        invite = event.invite;
        const [roomId, address] = invite.split(";");
        const remote = new Client(address);
        patchClientReservation(remote);
        guest = await remote.joinById(roomId, { name: "ModBarrierGuest" });

        guest.onMessage("room:snapshot", snapshot => {
          const players = snapshot.players || [];
          if (players.length === 2 && !transferStarted) {
            transferStarted = true;
            send({ cmd: "modtransferstart", folder, transferId });
            send({
              cmd: "selectSong",
              song: {
                song: "transmitted-song",
                chart: "{}",
                difficulty: "Normal",
                stage: "stage",
                mod: folder,
                songKey: "transmitted-song"
              }
            });
          }
          if (snapshot.modTransferPending && !snapshot.song) {
            guestHiddenSong = true;
            const guestPlayer = players.find(player => !player.isHost);
            assert.ok(!guestPlayer?.ready, "guest must not become ready while mod transfer is pending");
            if (!guestReadyAttempted) {
              guestReadyAttempted = true;
              guest.send("room:ready", { ready: true });
            }
          }
          if (snapshot.song?.song === "transmitted-song" && !snapshot.modTransferPending) {
            guestSongReleased = true;
            const guestPlayer = players.find(player => !player.isHost);
            if (!guestReadySent && !guestPlayer?.ready) {
              guestReadySent = true;
              guest.send("room:ready", { ready: true });
            }
            maybeStart();
          }
        });
        guest.onMessage("room:error", packet => {
          if (String(packet?.message || "").includes("mod finishes installing")) {
            readyRejected = true;
            if (!installSent) {
              installSent = true;
              guest.send("room:modInstalled", { transferId, folder });
            }
          }
        });
        guest.onMessage("room:startSong", () => {
          guestStarted = true;
          maybeFinish();
        });
        guest.send("room:sync");
      } else if (event.type === "snapshot") {
        const players = event.players || [];
        if (event.modTransferPending && event.song?.song === "transmitted-song") {
          hostSawPendingSong = true;
        }
        if (event.song?.song === "transmitted-song" && !event.modTransferPending && players.length === 2) {
          const hostPlayer = players.find(player => player.isHost);
          const guestPlayer = players.find(player => !player.isHost);
          if (guestPlayer?.ready && !hostPlayer?.ready && !hostReadySent) {
            hostReadySent = true;
            send({ cmd: "ready", ready: true });
          }
        }
        if (guestSongReleased && players.length === 2 && players.every(player => player.ready)) {
          maybeStart();
        }
      } else if (event.type === "startSong") {
        hostStarted = true;
        maybeFinish();
      } else if (event.type === "error" || event.type === "roomError") {
        finish(new Error(event.message || "Bridge emitted an error."));
      }
    } catch (error) {
      finish(error);
    }
  }
});
child.on("error", error => finish(error));
child.on("exit", code => {
  if (!finished && code !== 0) finish(new Error("Bridge exited with code " + code));
});
setTimeout(() => {
  if (!finished) {
    try {
      assert.ok(transferStarted, "transfer should start");
      assert.ok(hostSawPendingSong, "host should see the selected song during transmission");
      assert.ok(guestHiddenSong, "guest should not see the song before installation");
      assert.ok(readyRejected, "guest READY attempt should be rejected before installation");
      assert.ok(guestSongReleased, "guest should receive the song after installation");
      assert.ok(hostReadySent && guestReadySent, "both players should be able to mark READY after installation");
      throw new Error("The deferred song did not reach startSong on both clients.");
    } catch (error) {
      finish(error);
    }
  }
}, 14000).unref();
