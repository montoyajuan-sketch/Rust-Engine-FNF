"use strict";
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
let guestPromptSeen = false;
let hostPromptSeen = false;
let hostReadySent = false;
let guestReadySent = false;
let guestReadyPending = false;
let songSent = false;
let lobbyReadySent = false;
let hostCountdown = false;
let guestCountdown = false;
let guestSafetyTimer = null;
let finished = false;

function send(command) {
  child.stdin.write(JSON.stringify(command) + "\n");
}

function fail(error) {
  if (finished) return;
  finished = true;
  clearTimeout(timeout);
  if (guestSafetyTimer) clearTimeout(guestSafetyTimer);
  console.error("READY_BARRIER_FAIL:", error?.stack || error);
  try { send({ cmd: "shutdown" }); } catch (_) {}
  setTimeout(() => { try { child.kill(); } catch (_) {} }, 500);
  process.exitCode = 1;
}

const timeout = setTimeout(() => fail(new Error("Ready barrier test timed out.")), 25000);

function finishIfReady() {
  if (!hostCountdown || !guestCountdown || finished) return;
  finished = true;
  clearTimeout(timeout);
  if (guestSafetyTimer) clearTimeout(guestSafetyTimer);
  console.log("READY_BARRIER_OK: both clients loaded, READY? appeared, one client's READY did not start countdown alone, and countdown began only after the second confirmation.");
  Promise.resolve(guest?.leave()).finally(() => {
    send({ cmd: "shutdown" });
    const safety = setTimeout(() => { try { child.kill(); } catch (_) {} }, 5000);
    safety.unref();
  });
}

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
        send({ cmd: "host", name: "ReadyHost", port: 27658, localOnly: true });
      } else if (event.type === "hostReady" && !invite) {
        invite = event.invite;
        const [roomId, address] = invite.split(";");
        const remote = new Client(address);
        patchClientReservation(remote);
        guest = await remote.joinById(roomId, { name: "ReadyGuest" });

        guest.onMessage("room:startSong", () => {
          guest.send("room:loaded");
        });

        guest.onMessage("room:readyPrompt", () => {
          guestPromptSeen = true;
          console.log("GUEST_READY_PROMPT");
          tryGuestConfirmAfterHostReady();
        });

        guest.onMessage("room:snapshot", snapshot => {
          const players = snapshot.players || [];
          if (!songSent && players.length === 2 && !snapshot.song) {
            songSent = true;
            send({
              cmd: "selectSong",
              song: { song: "ready-barrier-test", chart: "{}", difficulty: "Normal", stage: "stage", mod: "" }
            });
          }
          if (!lobbyReadySent && players.length === 2 && snapshot.song) {
            lobbyReadySent = true;
            send({ cmd: "ready", ready: true });
            guest.send("room:ready", { ready: true });
          }
          tryGuestConfirmAfterHostReady(snapshot);
        });

        guest.onMessage("room:beginCountdown", () => {
          guestCountdown = true;
          console.log("GUEST_COUNTDOWN_RELEASED");
          finishIfReady();
        });

        guest.send("room:sync");
      } else if (event.type === "startSong") {
        send({ cmd: "loaded" });
      } else if (event.type === "readyPrompt") {
        hostPromptSeen = true;
        console.log("HOST_READY_PROMPT");
        if (!hostReadySent) {
          hostReadySent = true;
          send({ cmd: "matchReady" });
        }
      } else if (event.type === "snapshot") {
        tryGuestConfirmAfterHostReady(event);
      } else if (event.type === "beginCountdown") {
        hostCountdown = true;
        console.log("HOST_COUNTDOWN_RELEASED");
        finishIfReady();
      } else if (event.type === "roomError" || event.type === "error") {
        fail(new Error(event.message || "Bridge emitted an error."));
      }
    } catch (error) {
      fail(error);
    }
  }
});

function tryGuestConfirmAfterHostReady(snapshot) {
  if (!guest || !guestPromptSeen || guestReadySent || guestReadyPending || !hostReadySent) return;
  const players = snapshot?.players || [];
  const hostPlayer = players.find(player => player.isHost);
  const guestPlayer = players.find(player => !player.isHost);
  if (!hostPlayer?.matchReady || guestPlayer?.matchReady) return;

  // Give the server a moment to prove it does not start on one confirmation.
  guestReadyPending = true;
  guestSafetyTimer = setTimeout(() => {
    if (finished || guestCountdown) return fail(new Error("Countdown started before the guest confirmed READY."));
    guestReadySent = true;
    guest.send("room:matchReady");
  }, 350);
}

child.on("error", fail);
child.on("exit", code => {
  if (!finished && code !== 0) fail(new Error("Bridge exited with code " + code));
});
