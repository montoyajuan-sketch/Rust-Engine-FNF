"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const os = require("node:os");
const path = require("node:path");
const http = require("node:http");
const { ModTransferManager } = require("./mod-transfer");

async function makeRoot(prefix) {
  return fs.mkdtemp(path.join(os.tmpdir(), prefix));
}
async function run() {
  const hostRoot = await makeRoot("refnf-host-");
  const guestRoot = await makeRoot("refnf-guest-");
  let server;
  try {
    const modDir = path.join(hostRoot, "mods", "Demo Mod");
    await fs.mkdir(path.join(modDir, "data", "demo-song"), { recursive: true });
    await fs.mkdir(path.join(modDir, "songs", "demo-song"), { recursive: true });
    await fs.writeFile(path.join(modDir, "pack.json"), JSON.stringify({ name: "Demo Mod" }));
    await fs.writeFile(path.join(modDir, "data", "demo-song", "demo-song.json"), '{"song":{"song":"Demo Song"}}');
    await fs.writeFile(path.join(modDir, "songs", "demo-song", "Inst.ogg"), Buffer.from("fake audio bytes"));
    const host = new ModTransferManager({ appRoot: hostRoot });
    const guest = new ModTransferManager({ appRoot: guestRoot });
    server = http.createServer();
    host.attachHttpServer(server);
    await new Promise((resolve, reject) => server.listen(0, "127.0.0.1", error => error ? reject(error) : resolve()));
    const address = server.address();
    let offer = null;
    const hostRoom = { send(type, packet) { if (type === "room:modOffer") offer = packet; } };
    await host.prepare("Demo Mod", "http://127.0.0.1:" + address.port, hostRoom, "Demo Song");
    assert.ok(offer, "host should publish a mod offer");
    assert.equal(offer.folder, "Demo Mod");
    let installed = false;
    const guestRoom = { send(type) { if (type === "room:modInstalled") installed = true; } };
    await guest.receiveOffer(offer, guestRoom);
    assert.equal(installed, true, "guest should report installed");
    const received = path.join(guestRoot, "mods", "Demo Mod");
    assert.equal(await fs.readFile(path.join(received, "pack.json"), "utf8"), JSON.stringify({ name: "Demo Mod" }));
    assert.equal(await fs.readFile(path.join(received, "songs", "demo-song", "Inst.ogg"), "utf8"), "fake audio bytes");
    assert.equal(await fs.readFile(path.join(guestRoot, "mods", ".rust-engine-online-" + Buffer.from("Demo Mod").toString("hex") + ".sha256"), "utf8"), offer.sha256 + "\n");
    const skinDir = path.join(hostRoot, "mods", "Character Skin");
    await fs.mkdir(path.join(skinDir, "assets", "characters"), { recursive: true });
    await fs.writeFile(path.join(skinDir, "assets", "characters", "dad.json"), '{"image":"characters/dad","camera_position":[120,-35]}');
    let skinOffer = null;
    let skinTransferStarted = false;
    const skinHostRoom = {
      send(type, packet) {
        if (type === "room:skinTransferStart") skinTransferStarted = true;
        if (type === "room:skinModOffer") skinOffer = packet;
      }
    };
    await host.prepare(
      "Character Skin",
      "http://127.0.0.1:" + address.port,
      skinHostRoom,
      "Dad skin",
      "skin"
    );
    assert.equal(skinTransferStarted, true, "skin transfer should use its own room start event");
    assert.ok(skinOffer, "host should publish a skin-mod offer");
    let skinInstalled = false;
    const skinGuestRoom = {
      send(type) {
        if (type === "room:skinModInstalled") skinInstalled = true;
      }
    };
    await guest.receiveOffer(skinOffer, skinGuestRoom, "skin");
    assert.equal(skinInstalled, true, "guest should acknowledge installed skin mod");
    assert.equal(
      await fs.readFile(path.join(guestRoot, "mods", "Character Skin", "assets", "characters", "dad.json"), "utf8"),
      '{"image":"characters/dad","camera_position":[120,-35]}'
    );
    console.log("MOD_TRANSFER_OK: mod and skin ZIPs exposed, downloaded, SHA-256 verified, safely extracted and installed.");
  } finally {
    if (server) await new Promise(resolve => server.close(resolve));
    await fs.rm(hostRoot, { recursive: true, force: true });
    await fs.rm(guestRoot, { recursive: true, force: true });
  }
}
run().catch(error => { console.error(error.stack || error); process.exitCode = 1; });
