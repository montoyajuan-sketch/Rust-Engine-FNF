"use strict";
const { spawn } = require("node:child_process");
const path = require("node:path");
const { Client } = require("@colyseus/sdk");

const bridgePath = path.join(__dirname, "bridge.js");
const child = spawn(process.execPath, [bridgePath], { stdio: ["pipe", "pipe", "inherit"] });
let pending = "";
let invite = null;
let finished = false;
let gotStart = false;
let gotHostRelay = false;
let gotGuestRelay = false;
let skinResetTestSent = false;
let gotSkinReset = false;
let joined = null;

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
  console.error("SELFTEST_FAIL:", error?.stack || error);
  try { send({cmd:"shutdown"}); } catch (_) {}
  setTimeout(() => { try { child.kill(); } catch (_) {} }, 500);
  process.exitCode = 1;
}
const timeout = setTimeout(() => fail(new Error("Self-test timed out.")), 20000);

function checkDone() {
  if (!gotStart || !gotHostRelay || !gotGuestRelay || !gotSkinReset || finished) return;
  finished = true;
  clearTimeout(timeout);
  console.log("SELFTEST_OK: host created room, guest joined, skin change cleared READY, both readied again, match started, and gameplay packets relayed in both directions.");
  Promise.resolve(joined?.leave()).finally(() => {
    send({cmd:"shutdown"});
    const safetyKill = setTimeout(() => {
      try { child.kill(); } catch (_) {}
    }, 5000);
    safetyKill.unref();
  });
}

child.stdout.setEncoding("utf8");
child.stdout.on("data", async chunk => {
  pending += chunk;
  const lines = pending.split(/\r?\n/);
  pending = lines.pop() || "";
  for (const line of lines) {
    if (!line.trim()) continue;
    let event;
    try { event = JSON.parse(line); } catch (_) { continue; }
    try {
      console.log("BRIDGE_EVENT:", event.type, event.message || event.roomId || "");
      if (event.type === "ready") {
        send({cmd:"host",name:"HostTest",port:27657,localOnly:true});
      } else if (event.type === "hostReady" && !invite) {
        invite = event.invite;
        const [roomId, address] = invite.split(";");
        const remote = new Client(address);
        patchClientReservation(remote);
        joined = await remote.joinById(roomId, {name:"GuestTest"});
        console.log("GUEST_JOINED:", joined.roomId);
        joined.onMessage("room:startSong", () => {
          console.log("GUEST_START_SONG");
          gotStart = true;
          joined.send("engine:event", {
            type:"score", score:1234, misses:0, combo:4, accuracy:100
          });
          checkDone();
        });
        joined.onMessage("engine:event", msg => {
          console.log("GUEST_ENGINE_EVENT:", msg.packet?.type);
          if (msg.packet?.type === "characterAnim") {
            gotGuestRelay = true;
            checkDone();
          }
        });
        let songSent = false;
        let readySent = false;
        joined.onMessage("room:snapshot", snapshot => {
          console.log("GUEST_SNAPSHOT:", snapshot.players?.length, !!snapshot.song);
          if (!songSent && snapshot.players?.length === 2 && !snapshot.song) {
            songSent = true;
            send({cmd:"selectSong",song:{song:"self-test",chart:"{}",difficulty:"Normal",stage:"stage",mod:""}});
          }
          if (!readySent && snapshot.players?.length === 2 && snapshot.song) {
            readySent = true;
            joined.send("room:ready",{ready:true});
          }

          const guestReady = snapshot.players?.length === 2 &&
            snapshot.players.some(player =>
              player.id !== snapshot.hostSessionId && player.ready);
          const allNotReady = snapshot.players?.length === 2 &&
            snapshot.players.every(player => !player.ready);
          if (guestReady && !skinResetTestSent) {
            // Change the host skin while only the guest has voted READY.
            skinResetTestSent = true;
            send({cmd:"setSkin",skin:["bf","","",""],skinAsPlayer:false});
          } else if (skinResetTestSent && !gotSkinReset && allNotReady &&
              snapshot.players.some(player => player.skinReported &&
                Array.isArray(player.skin) && player.skin[0] === "bf")) {
            gotSkinReset = true;
            console.log("SKIN_CHANGE_RESET_READY_OK");
            send({cmd:"ready",ready:true});
            joined.send("room:ready",{ready:true});
            checkDone();
          }
        });
        joined.send("room:sync");
      } else if (event.type === "engineEvent" && event.packet?.type === "score") {
        gotHostRelay = true;
        send({cmd:"send",packet:{type:"characterAnim",character:"bf",animation:"singLEFT"}});
        checkDone();
      } else if (event.type === "error" || event.type === "roomError") {
        fail(new Error(event.message || "Bridge emitted an error."));
      }
    } catch (error) {
      fail(error);
    }
  }
});
child.on("error", fail);
child.on("exit", (code) => {
  if (!finished && code !== 0) fail(new Error("Bridge exited with code "+code));
});
