"use strict";

const http = require("node:http");
const net = require("node:net");
const fs = require("node:fs");
const path = require("node:path");
const readline = require("node:readline");
const { spawn } = require("node:child_process");
const { Server, Room } = require("@colyseus/core");
const { Schema } = require("@colyseus/schema");
const { WebSocketTransport } = require("@colyseus/ws-transport");
const { Client } = require("@colyseus/sdk");
const { ModTransferManager, validModFolder } = require("./mod-transfer");
const { GameBananaDownloader } = require("./gamebanana");

const DEFAULT_PORT = 2567;
const MAX_PLAYERS = 2;
let gameServer = null;
let httpServer = null;
let cloudflared = null;
let room = null;
let client = null;
let hosted = false;
let tunnelUrl = "";
let closing = false;
let modTransfer = null;
let gameBanana = null;
const pendingOffers = new Map();

function emit(type, payload = {}) {
  try {
    process.stdout.write(JSON.stringify({ type, ...payload }) + "\n");
  } catch (_) {}
}

function log(message) {
  emit("log", { message: String(message) });
}

function offerFailedEvent(kind) {
  return kind === "skin" ? "room:skinModFailed" : kind === "stage" ? "room:stageFailed" : "room:modFailed";
}

function queueOffer(kind, payload, activeRoom) {
  if (!payload || !payload.transferId) return;
  const type = kind === "stage" ? "stageOffer" : kind === "skin" ? "skinModOffer" : "modOffer";
  emit(type, { ...payload, kind });
  if (hosted) return;
  const transferId = String(payload.transferId);
  if (!pendingOffers.has(transferId)) {
    pendingOffers.set(transferId, { kind, payload, room: activeRoom });
  }
}

function sendOfferFailure(pending, message) {
  const clean = String(message || "Instalación cancelada.").slice(0, 220);
  try {
    pending.room.send(offerFailedEvent(pending.kind), {
      transferId: pending.payload?.transferId || "",
      folder: pending.payload?.folder || "",
      stage: pending.payload?.stage || "",
      message: clean
    });
  } catch (_) {}
}

function emitOfferError(pending, message) {
  const folder = pending.payload?.folder || "";
  if (pending.kind === "skin") {
    emit("skinModTransferError", { folder, message });
  } else if (pending.kind === "stage") {
    emit("stageTransferError", { folder, stage: pending.payload?.stage || "", message });
  } else {
    emit("modTransferError", { folder, message });
  }
}

async function respondToOffer(command) {
  const transferId = String(command?.transferId || "");
  const pending = pendingOffers.get(transferId);
  if (!pending) throw new Error("La oferta de instalación ya no está disponible.");
  pendingOffers.delete(transferId);
  if (!command.accept) {
    sendOfferFailure(pending, "El invitado rechazó la instalación.");
    log("Online content declined: " + (pending.payload?.folder || transferId));
    return;
  }
  try {
    await modTransfer.receiveOffer(pending.payload, pending.room, pending.kind);
  } catch (error) {
    const message = String(error?.message || error);
    sendOfferFailure(pending, message);
    emitOfferError(pending, message);
    log("Online content installation failed: " + message);
  }
}


modTransfer = new ModTransferManager({ appRoot: path.resolve(__dirname, ".."), emit, log });
gameBanana = new GameBananaDownloader({ appRoot: path.resolve(__dirname, ".."), emit, log });

function probeLocalPort(port) {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    const onError = (error) => {
      probe.removeListener("listening", onListening);
      reject(error);
    };
    const onListening = () => {
      probe.removeListener("error", onError);
      const address = probe.address();
      const selectedPort = address && typeof address === "object" ? address.port : null;
      probe.close((error) => {
        if (error) return reject(error);
        if (!selectedPort) return reject(new Error("Windows did not return a valid TCP port."));
        resolve(selectedPort);
      });
    };
    probe.once("error", onError);
    probe.once("listening", onListening);
    probe.listen(port, "127.0.0.1");
  });
}

async function chooseLocalHostPort(requestedPort) {
  try {
    return { port: await probeLocalPort(requestedPort), changed: false };
  } catch (error) {
    if (error?.code !== "EADDRINUSE") throw error;
    const fallbackPort = await probeLocalPort(0);
    return { port: fallbackPort, changed: true };
  }
}

function createRuntimeTunnelConfig(options, requestedPort, actualPort) {
  const configuredPath = String(options.cloudflaredConfig || "").trim();
  const candidates = [
    configuredPath,
    process.env.USERPROFILE
      ? path.join(process.env.USERPROFILE, ".cloudflared", "config.yml")
      : ""
  ].filter(Boolean).map((candidate) => path.resolve(candidate));
  const configPath = candidates.find((candidate) => fs.existsSync(candidate) && fs.statSync(candidate).isFile());
  if (!configPath) {
    throw new Error(
      "Port " + requestedPort + " is occupied and " + actualPort +
      " was selected, but the custom tunnel config.yml could not be found. Set its path in Online Options to update the origin automatically."
    );
  }

  const original = fs.readFileSync(configPath, "utf8");
  const servicePattern = new RegExp(
    "(service:\\s*['\\x22]?https?://(?:127\\.0\\.0\\.1|localhost):)" + requestedPort + "(?=\\s|['\\x22]|$)",
    "gi"
  );
  if (!servicePattern.test(original)) {
    throw new Error(
      "Port " + requestedPort + " is occupied. Port " + actualPort +
      " was reserved, but config.yml has no local service using port " + requestedPort +
      ". Update the tunnel service to http://127.0.0.1:" + actualPort +
      " or free the original port. The original config file was not changed."
    );
  }

  servicePattern.lastIndex = 0;
  const updated = original.replace(servicePattern, (match) => match.replace(String(requestedPort), String(actualPort)));
  const extension = path.extname(configPath) || ".yml";
  const baseName = path.basename(configPath, path.extname(configPath));
  const runtimePath = path.join(
    path.dirname(configPath),
    baseName + ".rust-engine-" + process.pid + "-" + actualPort + "-" + Date.now() + extension
  );
  fs.writeFileSync(runtimePath, updated, { encoding: "utf8", flag: "wx" });
  return runtimePath;
}

function normalizeWsUrl(value) {
  const input = String(value || "").trim();
  if (!input) throw new Error("La dirección del servidor está vacía.");
  let url;
  try {
    url = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(input) ? input : "wss://" + input);
  } catch (_) {
    throw new Error("La dirección del servidor no es válida.");
  }
  const local = url.hostname === "localhost" || url.hostname === "127.0.0.1" ||
    url.hostname === "::1" || url.hostname === "[::1]";
  if (url.protocol === "https:") {
    url.protocol = "wss:";
  } else if (url.protocol === "http:") {
    if (!local) throw new Error("El servidor debe usar wss:// (HTTPS).");
    url.protocol = "ws:";
  } else if (url.protocol === "ws:") {
    if (!local) throw new Error("El servidor debe usar wss:// (HTTPS).");
  } else if (url.protocol !== "wss:") {
    throw new Error("El servidor debe usar wss:// (HTTPS).");
  }
  if (!url.hostname || url.username || url.password) {
    throw new Error("La dirección del servidor no es válida.");
  }
  return url.toString().replace(/\/+$/, "");
}

function patchClientReservation(client) {
  const original = client.consumeSeatReservation.bind(client);
  client.consumeSeatReservation = async (reservation, ...args) => {
    // Colyseus 0.17's matchmaking endpoint can return the room descriptor
    // flattened, while some SDK builds consume the nested response shape.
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

function parseInvite(input) {
  const raw = String(input || "").trim();
  if (!raw) throw new Error("Introduce el código o enlace de invitación.");

  // Compatible with Psych Online room codes: ROOMID;wss://host
  let roomId = "";
  let address = "";
  const splitAt = raw.indexOf(";");
  if (splitAt >= 0) {
    roomId = raw.slice(0, splitAt).trim();
    address = normalizeWsUrl(raw.slice(splitAt + 1));
  } else {
    // Also accept ROOMID@wss://host and URL#ROOMID.
    const at = raw.indexOf("@");
    if (at >= 0) {
      roomId = raw.slice(0, at).trim();
      address = normalizeWsUrl(raw.slice(at + 1));
    } else {
      const hash = raw.lastIndexOf("#");
      if (hash > 0) {
        address = normalizeWsUrl(raw.slice(0, hash));
        roomId = raw.slice(hash + 1).trim();
      }
    }
  }

  if (!roomId || !address) {
    throw new Error("Formato esperado: CODIGO;wss://direccion-del-host");
  }
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(roomId)) {
    throw new Error("El código de sala no es válido.");
  }
  return { roomId, address };
}

class PartyState extends Schema {}

class PlayerHostedRoom extends Room {
  onCreate(options) {
    this.setState(new PartyState());
    this.maxClients = MAX_PLAYERS;
    this.autoDispose = true;
    this.hostSessionId = null;
    this.sequence = 0;
    this.players = new Map();
    this.song = null;
    this.activeModTransfer = null;
    this.pendingModSongPacket = null;
    this.started = false;
    this.readyPromptSent = false;
    this.countdownStarted = false;
    this.createdAt = Date.now();
    this.activeSkinTransfer = null;
    this.activeStageTransfer = null;
    this.settings = {
      anarchyMode: false,
      allPlayersChoose: false,
      oneLaneMode: "off",
      hideGF: false,
      disableSkins: false,
      winCondition: 0,
      selectedStage: "chart",
      stageMod: "",
      gameModifiers: {
        scrollType: "multiplicative",
        scrollSpeed: 1,
        songSpeed: 1,
        healthGain: 1,
        healthLoss: 1,
        instakill: false,
        practice: false,
        botplay: false
      }
    };
    this.onMessage("room:settings", (sender, packet) => {
      if (sender.sessionId !== this.hostSessionId || this.started || this.activeStageTransfer || !packet || typeof packet !== "object") {
        sender.send("room:error", { message: "Solo el host puede cambiar los ajustes antes de iniciar." });
        return;
      }
      const booleanKeys = ["anarchyMode", "allPlayersChoose", "hideGF", "disableSkins"];
      for (const key of booleanKeys) {
        if (typeof packet[key] === "boolean") this.settings[key] = packet[key];
      }
      const laneMode = String(packet.oneLaneMode || this.settings.oneLaneMode).toLowerCase();
      if (["off", "bf", "dad"].includes(laneMode)) {
        this.settings.oneLaneMode = laneMode;
        for (const [sessionId, roomPlayer] of this.players.entries()) {
          roomPlayer.side = laneMode === "off"
            ? (sessionId === this.hostSessionId ? "bf" : "dad")
            : laneMode;
        }
      }
      if (Number.isInteger(packet.winCondition) && packet.winCondition >= 0 && packet.winCondition <= 4) {
        this.settings.winCondition = packet.winCondition;
      }
      if (typeof packet.selectedStage === "string" && /^[A-Za-z0-9_-]{1,80}$/.test(packet.selectedStage)) {
        this.settings.selectedStage = packet.selectedStage;
      }
      if (typeof packet.stageMod === "string" && (!packet.stageMod || validModFolder(packet.stageMod))) {
        this.settings.stageMod = packet.stageMod;
      }
      if (packet.gameModifiers && typeof packet.gameModifiers === "object" && !Array.isArray(packet.gameModifiers)) {
        const mods = packet.gameModifiers;
        if (["multiplicative", "constant"].includes(mods.scrollType)) this.settings.gameModifiers.scrollType = mods.scrollType;
        const bounded = [
          ["scrollSpeed", 0.35, 6],
          ["songSpeed", 0.5, 3],
          ["healthGain", 0, 5],
          ["healthLoss", 0.5, 5]
        ];
        for (const [key, min, max] of bounded) {
          if (Number.isFinite(mods[key])) this.settings.gameModifiers[key] = Math.min(max, Math.max(min, Number(mods[key])));
        }
        for (const key of ["instakill", "practice", "botplay"]) {
          if (typeof mods[key] === "boolean") this.settings.gameModifiers[key] = mods[key];
        }
      }
      for (const roomPlayer of this.players.values()) roomPlayer.ready = false;
      this.broadcastSnapshot();
    });
    this.onMessage("room:setSide", (sender, packet) => {
      if (this.started) {
        sender.send("room:error", { message: "No se puede cambiar de lado durante la partida." });
        return;
      }
      const player = this.players.get(sender.sessionId);
      const side = String(packet && packet.side || "").toLowerCase();
      if (!player || (side !== "bf" && side !== "dad")) return;
      player.side = side;
      for (const current of this.players.values()) current.ready = false;
      this.broadcastSnapshot();
    });
    this.onMessage("room:stageTransferStart", (sender, packet) => {
      if (sender.sessionId !== this.hostSessionId || this.started || this.activeStageTransfer ||
          this.activeModTransfer || this.activeSkinTransfer || this.players.size < 2 ||
          !packet || !/^[a-f0-9]{32}$/.test(String(packet.transferId || "")) ||
          !validModFolder(String(packet.folder || "")) ||
          !/^[A-Za-z0-9_-]{1,80}$/.test(String(packet.stage || ""))) {
        sender.send("room:error", { message: "No se puede iniciar la sincronizaci├│n del stage." });
        return;
      }
      this.activeStageTransfer = {
        transferId: packet.transferId,
        folder: packet.folder,
        stage: packet.stage,
        senderSessionId: sender.sessionId
      };
      for (const roomPlayer of this.players.values()) roomPlayer.ready = false;
      this.broadcastSnapshot();
    });
    this.onMessage("room:stageOffer", (sender, packet) => {
      const active = this.activeStageTransfer;
      if (!active || sender.sessionId !== this.hostSessionId || this.started ||
          !packet || packet.transferId !== active.transferId || packet.folder !== active.folder ||
          packet.stage !== active.stage || !/^[a-f0-9]{64}$/i.test(String(packet.sha256 || "")) ||
          !/^[a-f0-9]{64}$/i.test(String(packet.contentHash || "")) ||
          typeof packet.url !== "string" || !packet.url.startsWith("https://") ||
          !Number.isSafeInteger(packet.size) || packet.size <= 0 || packet.size > 512 * 1024 * 1024) return;
      for (const peer of this.clients) {
        if (peer.sessionId !== sender.sessionId) peer.send("room:stageOffer", packet);
      }
    });
    this.onMessage("room:stageProgress", (sender, packet) => {
      const active = this.activeStageTransfer;
      if (!active || sender.sessionId === this.hostSessionId || packet?.transferId !== active.transferId) return;
      const player = this.players.get(sender.sessionId);
      this.broadcast("room:stageProgress", { ...packet, player: player?.name || "Player" }, { except: sender });
    });    this.onMessage("room:stageInstalled", (sender, packet) => {
      const active = this.activeStageTransfer;
      if (!active || sender.sessionId === this.hostSessionId ||
          packet?.transferId !== active.transferId || packet?.folder !== active.folder) return;
      const player = this.players.get(sender.sessionId);
      this.settings.selectedStage = active.stage;
      this.settings.stageMod = active.folder;
      this.activeStageTransfer = null;
      for (const roomPlayer of this.players.values()) roomPlayer.ready = false;
      this.broadcastSnapshot();
      this.broadcast("room:stageInstalled", {
        transferId: active.transferId,
        folder: active.folder,
        stage: active.stage,
        sessionId: sender.sessionId,
        player: player?.name || "Player"
      });
      this.broadcast("room:chat", {
        sessionId: sender.sessionId,
        name: "SYSTEM",
        message: "Stage " + active.stage + " synchronized.",
        timestamp: Date.now()
      });
    });
    this.onMessage("room:stageFailed", (sender, packet) => {
      const active = this.activeStageTransfer;
      if (!active || sender.sessionId === active.senderSessionId ||
          packet?.transferId !== active.transferId) return;
      this.activeStageTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:stageFailed", {
        transferId: active.transferId,
        stage: active.stage,
        message: String(packet.message || "Stage installation failed.").slice(0, 220)
      });
    });
    this.onMessage("room:stageTransferCancel", (sender, packet) => {
      const active = this.activeStageTransfer;
      if (!active || sender.sessionId !== active.senderSessionId ||
          packet?.transferId !== active.transferId) return;
      this.activeStageTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:stageFailed", {
        transferId: active.transferId,
        stage: active.stage,
        message: String(packet.message || "Stage packaging failed.").slice(0, 220)
      });
    });    this.onMessage("engine:event", (sender, packet) => this.handleEngineEvent(sender, packet));
    this.onMessage("room:chat", (sender, packet) => this.handleChat(sender, packet));
    this.onMessage("room:setSkin", (sender, packet) => {
      if (this.started) {
        sender.send("room:error", { message: "No se puede cambiar de personaje durante una partida." });
        return;
      }
      if (this.settings && this.settings.disableSkins) {
        sender.send("room:error", { message: "El host ha desactivado las skins de esta sala." });
        return;
      }

      const player = this.players.get(sender.sessionId);
      if (!player) return;
      const skin = packet?.skin;
      let nextSkin = null;
      if (skin != null) {
        if (!Array.isArray(skin) || skin.length !== 4 ||
            !/^[A-Za-z0-9_.-]{1,96}$/.test(String(skin[0] || "")) ||
            !/^$|^-[A-Za-z0-9_.-]{1,40}$/.test(String(skin[1] || "")) ||
            !/^$|^-[A-Za-z0-9_.-]{1,40}$/.test(String(skin[2] || "")) ||
            (String(skin[3] || "") && !validModFolder(String(skin[3])))) {
          sender.send("room:error", { message: "La selección de personaje contiene datos no válidos." });
          return;
        }
        nextSkin = skin.map(value => String(value || ""));
      }

      const nextSkinAsPlayer = !!packet?.skinAsPlayer;
      const changed = JSON.stringify(player.skin) !== JSON.stringify(nextSkin) ||
        player.skinAsPlayer !== nextSkinAsPlayer;
      player.skin = nextSkin;
      player.skinReported = true;
      player.skinAsPlayer = nextSkinAsPlayer;

      // A character change invalidates every previous READY vote. The room
      // stays connected, but both players must confirm again after skins sync.
      if (changed) {
        for (const roomPlayer of this.players.values()) {
          roomPlayer.ready = false;
        }
      }
      this.broadcastSnapshot();
    });
    this.onMessage("room:skinTransferStart", (sender, packet) => {
      if (this.started || this.players.size < 2 || this.activeSkinTransfer || this.activeModTransfer ||
          !this.players.has(sender.sessionId) || !packet ||
          !/^[a-f0-9]{32}$/.test(String(packet.transferId || "")) ||
          !validModFolder(String(packet.folder || ""))) return;
      this.activeSkinTransfer = {
        transferId: packet.transferId,
        folder: packet.folder,
        senderSessionId: sender.sessionId
      };
      log("Skin mod transfer started: " + packet.folder);
      this.broadcastSnapshot();
    });
    this.onMessage("room:skinModOffer", (sender, packet) => {
      const active = this.activeSkinTransfer;
      if (!active || active.senderSessionId !== sender.sessionId || this.started ||
          !packet || packet.transferId !== active.transferId || packet.folder !== active.folder ||
          !/^[a-f0-9]{64}$/i.test(String(packet.sha256 || "")) ||
          !/^[a-f0-9]{64}$/i.test(String(packet.contentHash || "")) ||
          typeof packet.url !== "string" || !packet.url.startsWith("https://") ||
          !Number.isSafeInteger(packet.size) || packet.size <= 0 || packet.size > 512 * 1024 * 1024) return;
      for (const peer of this.clients) {
        if (peer.sessionId !== sender.sessionId) peer.send("room:skinModOffer", packet);
      }
    });
    this.onMessage("room:skinModProgress", (sender, packet) => {
      const active = this.activeSkinTransfer;
      if (!active || active.senderSessionId === sender.sessionId ||
          packet?.transferId !== active.transferId) return;
      const player = this.players.get(sender.sessionId);
      this.broadcast("room:skinModProgress", { ...packet, player: player?.name || "Player" }, { except: sender });
    });
    this.onMessage("room:skinModInstalled", (sender, packet) => {
      const active = this.activeSkinTransfer;
      if (!active || sender.sessionId === active.senderSessionId ||
          packet?.transferId !== active.transferId || packet?.folder !== active.folder) return;
      const senderSessionId = active.senderSessionId;
      this.activeSkinTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:skinModInstalled", {
        ...packet,
        sessionId: sender.sessionId,
        senderSessionId,
        player: this.players.get(sender.sessionId)?.name || "Player"
      });
    });
    this.onMessage("room:skinModFailed", (sender, packet) => {
      const active = this.activeSkinTransfer;
      if (!active || sender.sessionId === active.senderSessionId ||
          packet?.transferId !== active.transferId) return;
      const senderSessionId = active.senderSessionId;
      this.activeSkinTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:skinModFailed", { ...packet, sessionId: sender.sessionId, senderSessionId });
    });
    this.onMessage("room:skinTransferCancel", (sender, packet) => {
      const active = this.activeSkinTransfer;
      if (!active || active.senderSessionId !== sender.sessionId ||
          packet?.transferId !== active.transferId) return;
      this.activeSkinTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:skinModFailed", {
        transferId: active.transferId,
        folder: active.folder,
        senderSessionId: sender.sessionId,
        sessionId: sender.sessionId,
        message: String(packet.message || "La preparación de la skin falló.").slice(0, 220)
      });
    });
    this.onMessage("room:modTransferStart", (sender, packet) => {
      if (sender.sessionId !== this.hostSessionId || this.started || this.activeSkinTransfer ||
          !packet || !/^[a-f0-9]{32}$/.test(String(packet.transferId || "")) ||
          !validModFolder(String(packet.folder || ""))) return;
      this.activeModTransfer = { transferId: packet.transferId, folder: packet.folder };
      this.pendingModSongPacket = null;
      log("Mod transfer started: " + packet.folder);
      this.broadcastSnapshot();
    });
    this.onMessage("room:modOffer", (sender, packet) => {
      if (sender.sessionId !== this.hostSessionId || this.started) return;
      if (!packet || !validModFolder(String(packet.folder || "")) || !/^[a-f0-9]{32}$/.test(String(packet.transferId || "")) ||
          !/^[a-f0-9]{64}$/i.test(String(packet.sha256 || "")) ||
          typeof packet.url !== "string" || !packet.url.startsWith("https://") ||
          !Number.isSafeInteger(packet.size) || packet.size <= 0 || packet.size > 512 * 1024 * 1024) return;
      if (!this.activeModTransfer || packet.transferId !== this.activeModTransfer.transferId ||
          packet.folder !== this.activeModTransfer.folder) return;
      log("Mod transmission offered: " + this.activeModTransfer.folder);
      this.broadcast("room:modOffer", packet);
    });
    this.onMessage("room:modProgress", (sender, packet) => {
      if (!this.activeModTransfer || sender.sessionId === this.hostSessionId ||
          packet?.transferId !== this.activeModTransfer.transferId) return;
      const player = this.players.get(sender.sessionId);
      this.broadcast("room:modProgress", { ...packet, player: player?.name || "Player" });
    });
    this.onMessage("room:modInstalled", (sender, packet) => {
      if (!this.activeModTransfer || sender.sessionId === this.hostSessionId ||
          packet?.transferId !== this.activeModTransfer.transferId ||
          packet?.folder !== this.activeModTransfer.folder) return;
      const player = this.players.get(sender.sessionId);
      const notice = (player?.name || "Player") + " downloaded and installed " + this.activeModTransfer.folder + ".";
      if (this.pendingModSongPacket) {
        this.song = this.pendingModSongPacket;
        this.pendingModSongPacket = null;
        for (const roomPlayer of this.players.values()) {
          roomPlayer.ready = false;
          roomPlayer.loaded = false;
          roomPlayer.matchReady = false;
        }
      }
      this.activeModTransfer = null;
      this.broadcastSnapshot();
      this.broadcast("room:chat", { sessionId: sender.sessionId, name: "SYSTEM", message: notice, timestamp: Date.now() });
      this.broadcast("room:modInstalled", { ...packet, sessionId: sender.sessionId, player: player?.name || "Player" });
    });
    this.onMessage("room:modCancel", (sender, packet) => {
      if (sender.sessionId !== this.hostSessionId ||
          !this.activeModTransfer || packet?.transferId !== this.activeModTransfer.transferId) return;
      this.activeModTransfer = null;
      this.pendingModSongPacket = null;
      this.song = null;
      this.broadcastSnapshot();
      this.broadcast("room:chat", { sessionId: sender.sessionId, name: "SYSTEM",
        message: "Mod transmission cancelled: " + String(packet.message || "packing failed").slice(0, 120), timestamp: Date.now() });
    });
    this.onMessage("room:modFailed", (sender, packet) => {
      if (!this.activeModTransfer || sender.sessionId === this.hostSessionId ||
          packet?.transferId !== this.activeModTransfer.transferId) return;
      const player = this.players.get(sender.sessionId);
      this.broadcast("room:chat", { sessionId: sender.sessionId, name: "SYSTEM",
        message: (player?.name || "Player") + " could not install the mod: " + String(packet.message || "unknown error").slice(0, 120), timestamp: Date.now() });
      this.broadcast("room:modFailed", { ...packet, sessionId: sender.sessionId });
      this.activeModTransfer = null;
      this.pendingModSongPacket = null;
      this.song = null;
      this.broadcastSnapshot();
    });
    this.onMessage("room:clearSong", (sender) => {
      if (sender.sessionId !== this.hostSessionId || this.started) return;
      this.song = null;
      this.pendingModSongPacket = null;
      this.activeModTransfer = null;
      for (const player of this.players.values()) {
        player.ready = false;
        player.loaded = false;
        player.matchReady = false;
      }
      this.broadcastSnapshot();
    });
    this.onMessage("room:sync", (sender) => {
      log("Room sync requested by " + sender.sessionId);
      this.sendSnapshot(sender);
    });
    this.onMessage("room:loaded", (sender) => {
      const player = this.players.get(sender.sessionId);
      if (!player || !this.started) return;
      player.loaded = true;
      player.matchReady = false;
      log("Song loaded by " + player.name + " (" + sender.sessionId + ")");
      this.broadcastSnapshot();
      this.maybeShowReadyPrompt();
    });
    this.onMessage("room:matchReady", (sender) => {
      const player = this.players.get(sender.sessionId);
      if (!player || !this.readyPromptSent || !player.loaded) return;
      player.matchReady = true;
      log("Match READY from " + player.name + " (" + sender.sessionId + ")");
      this.broadcastSnapshot();
      this.maybeBeginCountdown();
    });
    this.onMessage("room:ready", (sender, packet) => {
      log("Ready received from " + sender.sessionId + ": " + !!packet?.ready);
      const player = this.players.get(sender.sessionId);
      if (!player) return;
      if (!this.song || this.activeModTransfer || this.activeSkinTransfer || this.activeStageTransfer) {
        player.ready = false;
        sender.send("room:error", { message: "Wait until the mod finishes installing before marking READY." });
        this.broadcastSnapshot();
        return;
      }
      player.ready = !!packet?.ready;
      this.broadcastSnapshot();
      this.maybeStart();
    });
    this.onMessage("room:selectSong", (sender, packet) => {
      log("Song selection received from " + sender.sessionId);
      if (sender.sessionId !== this.hostSessionId && !this.settings.allPlayersChoose) {
        sender.send("room:error", { message: "Solo el host puede seleccionar la canciÃ³n." });
        return;
      }
      if (this.activeSkinTransfer) {
        sender.send("room:error", { message: "Espera a que termine la sincronización de skins antes de elegir canción." });
        return;
      }
      const song = String(packet?.song || "").trim();
      const chart = String(packet?.chart || "");
      if (!song || !chart || Buffer.byteLength(chart, "utf8") > 12 * 1024 * 1024) {
        sender.send("room:error", { message: "La canciÃ³n o el chart no son vÃ¡lidos." });
        return;
      }
      const selectedSong = {
        song,
        chart,
        difficulty: String(packet?.difficulty || "Normal"),
        stage: String(packet?.stage || "stage"),
        mod: String(packet?.mod || ""),
        songKey: String(packet?.songKey || "")
      };
      if (selectedSong.mod && this.activeModTransfer && selectedSong.mod === this.activeModTransfer.folder) {
        this.pendingModSongPacket = selectedSong;
        for (const player of this.players.values()) {
          player.ready = false;
          player.loaded = false;
          player.matchReady = false;
        }
        this.readyPromptSent = false;
        this.countdownStarted = false;
        this.started = false;
        this.broadcastSnapshot();
        return;
      }
      this.song = selectedSong;
      for (const player of this.players.values()) {
        player.ready = false;
        player.loaded = false;
        player.matchReady = false;
      }
      this.readyPromptSent = false;
      this.countdownStarted = false;
      this.started = false;
      this.broadcastSnapshot();
    });
    this.onMessage("room:start", (sender) => {
      if (sender.sessionId !== this.hostSessionId && !this.settings.anarchyMode) {
        sender.send("room:error", { message: "Solo el host puede iniciar la partida." });
        return;
      }
      this.maybeStart();
    });
    this.onMessage("room:end", (sender) => {
      if (sender.sessionId !== this.hostSessionId) return;
      this.readyPromptSent = false;
      this.countdownStarted = false;
      this.started = false;
      for (const player of this.players.values()) {
        player.ready = false;
        player.loaded = false;
        player.matchReady = false;
        player.score = 0;
        player.misses = 0;
        player.combo = 0;
        player.accuracy = 0;
      }
      this.broadcastSnapshot();
      this.broadcast("room:ended", { by: sender.sessionId });
    });
  }

  onJoin(client, options) {
    log("Player joined: " + (options?.name || "Player") + " (" + client.sessionId + ")");
    if (this.players.size >= MAX_PLAYERS) {
      client.leave(4000, "La sala ya estÃ¡ llena.");
      return;
    }
    const isHost = this.hostSessionId === null;
    if (isHost) this.hostSessionId = client.sessionId;
    const side = isHost ? "bf" : "dad";
    this.players.set(client.sessionId, {
      id: client.sessionId,
      name: cleanName(options?.name),
      side,
      isHost,
      ready: false,
      loaded: false,
      matchReady: false,
      score: 0,
      misses: 0,
      skin: null,
      skinReported: false,
      skinAsPlayer: false,
      combo: 0,
      accuracy: 0,
      connectedAt: Date.now()
    });
    // The bridge emits the authoritative session/role after joinById resolves.
    // Avoid sending a welcome packet before clients have registered handlers.
    this.broadcastSnapshot();
  }

  onLeave(client) {
    const wasHost = client.sessionId === this.hostSessionId;
    this.players.delete(client.sessionId);
    if (this.activeSkinTransfer) {
      const active = this.activeSkinTransfer;
      this.activeSkinTransfer = null;
      this.broadcast("room:skinModFailed", {
        transferId: active.transferId, folder: active.folder,
        senderSessionId: active.senderSessionId, sessionId: client.sessionId,
        message: "Un jugador se desconectó durante la sincronización de skins."
      });
    }
    if (!wasHost && this.activeModTransfer) {
      const aborted = { transferId: this.activeModTransfer.transferId, folder: this.activeModTransfer.folder, message: "The guest disconnected during mod transfer." };
      this.activeModTransfer = null;
      this.pendingModSongPacket = null;
      this.song = null;
      this.broadcast("room:modTransferAborted", aborted);
    }
    this.broadcast("room:playerLeft", { sessionId: client.sessionId, hostLeft: wasHost });
    this.broadcastSnapshot();
    if (wasHost) {
      for (const other of this.clients) {
        other.send("room:error", { message: "El host cerrÃ³ la partida." });
        other.leave(4001, "Host disconnected.");
      }
    }
  }

  handleChat(sender, packet) {
    const player = this.players.get(sender.sessionId);
    if (!player) return;
    const message = String(packet?.message || "").trim().slice(0, 240);
    if (!message) return;
    this.broadcast("room:chat", {
      sessionId: sender.sessionId,
      name: player.name,
      message,
      timestamp: Date.now()
    });
  }

  handleEngineEvent(sender, packet) {
    if (!this.players.has(sender.sessionId) || !packet || typeof packet !== "object") return;
    const encoded = JSON.stringify(packet);
    if (encoded.length > 32_000) return;
    const type = String(packet.type || "");
    const allowed = new Set([
      "noteHit", "noteMiss", "noteHold", "characterAnim", "strumAnim",
      "score", "health", "combo", "songPosition", "pause", "resume",
      "gameplayEvent", "result"
    ]);
    if (!allowed.has(type)) return;

    const player = this.players.get(sender.sessionId);
    if (type === "score") {
      player.score = finiteNumber(packet.score, player.score);
      player.misses = finiteNumber(packet.misses, player.misses);
      player.combo = finiteNumber(packet.combo, player.combo);
      player.accuracy = finiteNumber(packet.accuracy, player.accuracy);
      this.broadcastSnapshot();
    }

    this.sequence += 1;
    this.broadcast("engine:event", {
      sequence: this.sequence,
      sessionId: sender.sessionId,
      side: player.side,
      packet
    }, { except: sender });
  }

  maybeStart() {
    if (this.started || !this.song || this.activeModTransfer || this.activeSkinTransfer ||
        this.activeStageTransfer || this.players.size < 2) return;
    const allReady = [...this.players.values()].every((player) => player.ready);
    if (!allReady) return;
    this.started = true;
    this.readyPromptSent = false;
    this.countdownStarted = false;
    for (const player of this.players.values()) {
      player.loaded = false;
      player.matchReady = false;
    }
    this.broadcastSnapshot();
    this.broadcast("room:startSong", {
      song: this.song,
      startAt: Date.now() + 2500
    });
  }

  maybeShowReadyPrompt() {
    if (!this.started || this.readyPromptSent || this.players.size < 2) return;
    const allLoaded = [...this.players.values()].every((player) => player.loaded);
    if (!allLoaded) return;
    this.readyPromptSent = true;
    log("All players loaded. Showing READY? prompt.");
    this.broadcast("room:readyPrompt", {});
  }

  maybeBeginCountdown() {
    if (!this.started || !this.readyPromptSent || this.countdownStarted) return;
    const allReady = [...this.players.values()].every((player) => player.loaded && player.matchReady);
    if (!allReady) return;
    this.countdownStarted = true;
    log("All players confirmed READY. Starting countdown.");
    this.broadcast("room:beginCountdown", { startAt: Date.now() + 750 });
  }

  makeSnapshot(sessionId = null) {
    const visibleSong = sessionId === this.hostSessionId && this.pendingModSongPacket
      ? this.pendingModSongPacket
      : this.song;
    return {
      roomId: this.roomId,
      hostSessionId: this.hostSessionId,
      players: [...this.players.values()],
      song: visibleSong,
      modTransferPending: !!this.activeModTransfer,
      skinTransferPending: !!this.activeSkinTransfer,
      stageTransferPending: !!this.activeStageTransfer,
      started: this.started,
      readyPromptSent: this.readyPromptSent,
      countdownStarted: this.countdownStarted,
      roomSettings: this.settings,
      maxPlayers: MAX_PLAYERS
    };
  }

  sendSnapshot(client) {
    client.send("room:snapshot", this.makeSnapshot(client.sessionId));
  }

  broadcastSnapshot() {
    for (const client of this.clients) this.sendSnapshot(client);
  }
}

function cleanName(value) {
  const name = String(value || "Player").replace(/[^\p{L}\p{N}_ -]/gu, "").trim().slice(0, 18);
  return name || "Player";
}

function finiteNumber(value, fallback = 0) {
  const number = Number(value);
  return Number.isFinite(number) ? number : fallback;
}

async function startLocalHost(options = {}) {
  if (room) throw new Error("Already connected to a room.");
  pendingOffers.clear();
  const requestedPort = Math.max(1024, Math.min(65535, Number(options.port) || DEFAULT_PORT));
  const selection = await chooseLocalHostPort(requestedPort);
  const port = selection.port;
  const hostName = cleanName(options.name);
  const hostOnly = options.tunnelMode === "custom";

  if (selection.changed) {
    emit("portFallback", { requestedPort, port });
    log("El puerto " + requestedPort + " esta ocupado. Se usara el puerto libre " + port + ".");
  }

  // Let Colyseus own HTTP and WebSocket routing on the selected listener.
  httpServer = http.createServer();
  modTransfer.attachHttpServer(httpServer);

  gameServer = new Server({
    // Song charts are shared as JSON packets; allow larger mod charts without
    // the ws default payload cap unexpectedly closing a peer connection.
    transport: new WebSocketTransport({ server: httpServer, maxPayload: 16 * 1024 * 1024 }),
    greet: false
  });
  gameServer.define("party", PlayerHostedRoom);

  try {
    await gameServer.listen(port, "127.0.0.1");
  } catch (error) {
    const code = error?.code || error?.cause?.code;
    const details = code === "EADDRINUSE"
      ? "Another process occupied port " + port + " just before server startup. Close that app and try again."
      : "Could not start the local server at 127.0.0.1:" + port + ": " + (error?.message || error);
    throw new Error(details);
  }

  const boundAddress = httpServer.address();
  const actualPort = boundAddress && typeof boundAddress === "object" ? boundAddress.port : port;
  hosted = true;
  emit("serverReady", { port: actualPort, requestedPort, hostName });
  log("Local server started on port " + actualPort + ".");

  try {
    const localClient = new Client("ws://127.0.0.1:" + actualPort);
    patchClientReservation(localClient);
    room = await localClient.create("party", { name: hostName });
    client = localClient;
    attachRoomEvents(room);

    if (options.localOnly) {
      tunnelUrl = "ws://127.0.0.1:" + actualPort;
      emit("tunnelUrl", { address: tunnelUrl, localOnly: true });
    } else if (hostOnly) {
      await startCustomTunnel(options, actualPort, requestedPort);
    } else {
      await startQuickTunnel(options, actualPort);
    }
  } catch (error) {
    await stopHost();
    throw error;
  }

  emit("hostReady", {
    roomId: room.roomId,
    sessionId: room.sessionId,
    address: tunnelUrl,
    invite: makeInvite(room.roomId, tunnelUrl)
  });
}

function makeInvite(roomId, address) {
  const ws = normalizeWsUrl(address);
  return roomId + ";" + ws;
}

let skinUploadServer = null;
let skinCloudflared = null;
let skinTunnelAddress = "";

async function ensureSkinUploadTunnel(options = {}) {
  if (hosted) {
    if (!tunnelUrl) throw new Error("El túnel del anfitrión todavía no está listo.");
    return tunnelUrl;
  }
  if (skinTunnelAddress && skinCloudflared && skinCloudflared.exitCode === null) {
    return skinTunnelAddress;
  }
  if (!skinUploadServer) {
    skinUploadServer = http.createServer();
    modTransfer.attachHttpServer(skinUploadServer);
    await new Promise((resolve, reject) => {
      skinUploadServer.once("error", reject);
      skinUploadServer.listen(0, "127.0.0.1", resolve);
    });
  }
  const address = skinUploadServer.address();
  if (!address || typeof address !== "object") throw new Error("No se pudo abrir el servidor temporal de skins.");
  const executable = String(options.cloudflaredPath || "").trim() || path.join(__dirname, "cloudflared.exe");
  return new Promise((resolve, reject) => {
    let discovered = "";
    let registered = false;
    let settled = false;
    const finish = (error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timeout);
      if (error) {
        skinTunnelAddress = "";
        const failedProcess = skinCloudflared;
        skinCloudflared = null;
        if (failedProcess && failedProcess.exitCode === null) {
          try { failedProcess.kill(); } catch (_) {}
        }
        reject(error);
      } else {
        skinTunnelAddress = discovered;
        log("Skin transfer tunnel ready: " + skinTunnelAddress);
        resolve(skinTunnelAddress);
      }
    };
    const timeout = setTimeout(() => finish(new Error("El túnel temporal de skins no conectó en 60 segundos.")), 60000);
    timeout.unref();
    skinCloudflared = spawn(executable, [
      "tunnel", "--url", "http://127.0.0.1:" + address.port, "--no-autoupdate"
    ], { windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
    const inspect = (chunk) => {
      const output = String(chunk);
      const match = output.match(/https:\/\/[a-z0-9-]+\.trycloudflare\.com/i);
      if (match && !discovered) discovered = match[0];
      if (/Registered tunnel connection/i.test(output)) registered = true;
      if (/failed to connect|unable to reach the origin/i.test(output)) {
        finish(new Error("Cloudflare no pudo abrir el túnel temporal de skins."));
        return;
      }
      if (discovered && registered) finish(null);
    };
    skinCloudflared.stdout.on("data", inspect);
    skinCloudflared.stderr.on("data", (chunk) => { inspect(chunk); log(String(chunk).trim()); });
    skinCloudflared.once("error", (error) => finish(new Error("No se pudo iniciar Cloudflared para skins: " + error.message)));
    skinCloudflared.once("exit", (code) => {
      if (!settled) finish(new Error("El túnel temporal de skins terminó antes de conectar (código " + code + ")."));
      else if (code !== 0 && !closing) emit("skinTunnelStopped", { code });
    });
  });
}

async function stopSkinUploadTunnel() {
  const processToStop = skinCloudflared;
  skinCloudflared = null;
  skinTunnelAddress = "";
  if (processToStop && processToStop.exitCode === null) {
    await new Promise((resolve) => {
      const timeout = setTimeout(resolve, 1500);
      timeout.unref();
      processToStop.once("exit", () => { clearTimeout(timeout); resolve(); });
      processToStop.kill();
    });
  }
  const server = skinUploadServer;
  skinUploadServer = null;
  if (server && server.listening) {
    await new Promise((resolve) => server.close(() => resolve()));
  }
}

async function startQuickTunnel(options, port) {
  const executable = String(options.cloudflaredPath || "").trim() ||
    path.join(__dirname, "cloudflared.exe");
  await startCloudflared(executable, ["tunnel", "--url", "http://127.0.0.1:" + port, "--no-autoupdate"]);
}

async function startCustomTunnel(options, port, requestedPort = port) {
  const executable = String(options.cloudflaredPath || "").trim() ||
    path.join(__dirname, "cloudflared.exe");
  const name = String(options.tunnelName || "").trim();
  const address = String(options.customUrl || "").trim();
  if (!name || !address) {
    throw new Error("Custom mode requires a Cloudflare tunnel name and hostname.");
  }

  tunnelUrl = normalizeWsUrl(address);
  const args = ["tunnel", "run", name];
  let runtimeConfigPath = null;
  let configPath = String(options.cloudflaredConfig || "").trim();

  try {
    if (port !== requestedPort) {
      runtimeConfigPath = createRuntimeTunnelConfig(options, requestedPort, port);
      configPath = runtimeConfigPath;
      log("Using a temporary copy of the tunnel config for port " + port + ". The original config is preserved.");
    }
    if (configPath) args.unshift("--config", configPath);
    await spawnCustom(executable, args);
  } finally {
    if (runtimeConfigPath) {
      try { fs.unlinkSync(runtimeConfigPath); } catch (_) {}
    }
  }

  log("Starting configured Cloudflare tunnel: " + name + ".");
  emit("tunnelUrl", { address: tunnelUrl, custom: true });
}
function spawnCustom(executable, args) {
  return new Promise((resolve, reject) => {
    cloudflared = spawn(executable, args, { windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
    let settled = false;
    let timeout = null;

    const finish = (error) => {
      if (settled) return;
      settled = true;
      if (timeout) clearTimeout(timeout);
      if (error) reject(error);
      else resolve();
    };
    const inspect = (chunk) => {
      const output = String(chunk).trim();
      if (output) log(output);
      // Do not show a copyable invite until Cloudflare confirms the connector
      // is actually registered in the named tunnel.
      if (/Registered tunnel connection/i.test(output)) finish();
      if (/failed to connect|unable to reach the origin/i.test(output)) {
        finish(new Error("Cloudflare could not establish the named-tunnel connection: " + output));
      }
    };

    cloudflared.stderr.on("data", inspect);
    cloudflared.stdout.on("data", inspect);
    cloudflared.once("spawn", () => {
      timeout = setTimeout(() => {
        finish(new Error("The configured Cloudflare tunnel did not connect within 25 seconds. Check its credentials and DNS route."));
      }, 25000);
      timeout.unref();
    });
    cloudflared.once("error", (error) => {
      finish(new Error("Could not start Cloudflared: " + error.message));
      if (!settled && !closing) emit("error", { message: error.message });
    });
    cloudflared.on("exit", (code) => {
      if (!settled) {
        finish(new Error("Cloudflared exited before connecting (code " + code + ")."));
      } else if (!closing) {
        emit("tunnelStopped", { code });
      }
    });
  });
}

function startCloudflared(executable, args) {
  return new Promise((resolve, reject) => {
    let settled = false;
    let discoveredUrl = "";
    let registered = false;
    cloudflared = spawn(executable, args, { windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
    const inspect = (chunk) => {
      const text = String(chunk);
      const match = text.match(/https:\/\/[a-z0-9-]+\.trycloudflare\.com/i);
      if (match && !discoveredUrl) discoveredUrl = match[0];
      if (/Registered tunnel connection/i.test(text)) registered = true;
      // Cloudflare prints the Quick Tunnel URL before its connector is live.
      // Do not expose an invite until the tunnel has registered successfully.
      if (!settled && discoveredUrl && registered) {
        settled = true;
        tunnelUrl = discoveredUrl;
        emit("tunnelUrl", { address: tunnelUrl, custom: false });
        resolve();
      }
    };
    cloudflared.stdout.on("data", (chunk) => { inspect(chunk); });
    cloudflared.stderr.on("data", (chunk) => { inspect(chunk); log(String(chunk).trim()); });
    cloudflared.on("error", (error) => {
      if (!settled) {
        settled = true;
        reject(new Error("No se pudo iniciar Cloudflared: " + error.message));
      } else {
        emit("error", { message: error.message });
      }
    });
    cloudflared.on("exit", (code) => {
      if (!settled) {
        settled = true;
        reject(new Error("Cloudflared terminÃ³ antes de generar la URL (cÃ³digo " + code + ")."));
      } else if (!closing) {
        emit("tunnelStopped", { code });
      }
    });
    const timeout = setTimeout(() => {
      if (!settled) {
        settled = true;
        reject(new Error("Cloudflared no generÃ³ una URL en 30 segundos."));
      }
    }, 30000);
    timeout.unref();
  });
}

async function joinRemote(options = {}) {
  if (room) throw new Error("Ya estÃ¡s conectado a una sala.");
  pendingOffers.clear();
  const invite = parseInvite(options.invite);
  const guestName = cleanName(options.name);
  const remoteClient = new Client(invite.address);
  patchClientReservation(remoteClient);
  client = remoteClient;
  emit("connecting", { address: invite.address, roomId: invite.roomId });
  room = await remoteClient.joinById(invite.roomId, { name: guestName });
  attachRoomEvents(room);
  emit("joined", {
    roomId: room.roomId,
    sessionId: room.sessionId,
    address: invite.address
  });
}

function attachRoomEvents(activeRoom) {
  activeRoom.onMessage("room:welcome", (payload) => emit("welcome", payload));
  activeRoom.onMessage("room:snapshot", (payload) => emit("snapshot", payload));
  activeRoom.onMessage("room:chat", (payload) => emit("chat", payload));
  activeRoom.onMessage("room:modOffer", (payload) => queueOffer("mod", payload, activeRoom));
  activeRoom.onMessage("room:stageOffer", (payload) => queueOffer("stage", payload, activeRoom));
  activeRoom.onMessage("room:stageProgress", (payload) => emit("stageTransferProgress", payload));
  activeRoom.onMessage("room:stageInstalled", (payload) => emit("stageInstalled", payload));
  activeRoom.onMessage("room:stageFailed", (payload) => emit("stageTransferError", payload));
  activeRoom.onMessage("room:skinModOffer", (payload) => queueOffer("skin", payload, activeRoom));
  activeRoom.onMessage("room:skinModProgress", (payload) => emit("skinModProgress", payload));
  activeRoom.onMessage("room:skinModInstalled", (payload) => emit("skinModInstalled", payload));
  activeRoom.onMessage("room:skinModFailed", (payload) => emit("skinModTransferError", payload));
  activeRoom.onMessage("room:modProgress", (payload) => emit("modProgress", payload));
  activeRoom.onMessage("room:modInstalled", (payload) => emit("modInstalled", payload));
  activeRoom.onMessage("room:modFailed", (payload) => emit("modTransferError", payload));
  activeRoom.onMessage("room:modTransferAborted", (payload) => {
    modTransfer.cleanup();

    emit("modTransferError", payload);
  });
  activeRoom.onMessage("room:playerLeft", (payload) => emit("playerLeft", payload));
  activeRoom.onMessage("room:startSong", (payload) => emit("startSong", payload));
  activeRoom.onMessage("room:ended", (payload) => emit("ended", payload));
  activeRoom.onMessage("room:readyPrompt", (payload) => emit("readyPrompt", payload));
  activeRoom.onMessage("room:beginCountdown", (payload) => emit("beginCountdown", payload));
  activeRoom.onMessage("room:error", (payload) => emit("roomError", payload));
  activeRoom.onMessage("engine:event", (payload) => emit("engineEvent", payload));
  activeRoom.onError((code, message) => emit("error", { message: "Colyseus " + code + ": " + message }));
  activeRoom.onLeave((code) => {
    pendingOffers.clear();
    emit("disconnected", { code });
    room = null;
    if (hosted) void stopHost();
    else { void stopSkinUploadTunnel(); modTransfer.cleanup(); }
  });
  // The host client may finish create() after the room's initial join messages.
  // Request a fresh snapshot only after all handlers are installed.
  try { activeRoom.send("room:sync"); } catch (_) {}
}

function sendRoom(type, payload = {}) {
  if (!room) throw new Error("No estÃ¡s conectado a una sala.");
  room.send(type, payload);
}

async function stopHost() {
  // room.leave() triggers the same onLeave callback, so make teardown
  // idempotent to avoid racing duplicate Colyseus/HTTP shutdown calls.
  if (closing) return;
  closing = true;
  pendingOffers.clear();
  try {
    if (room) {
      try { await room.leave(); } catch (_) {}
    }
    room = null;
    client = null;
    const tunnelProcess = cloudflared;
    cloudflared = null;
    if (tunnelProcess && tunnelProcess.exitCode === null) {
      await new Promise((resolve) => {
        const timeout = setTimeout(resolve, 1500);
        timeout.unref();
        tunnelProcess.once("exit", () => {
          clearTimeout(timeout);
          resolve();
        });
        tunnelProcess.kill();
      });
    }
    if (gameServer) {
      try { await gameServer.gracefullyShutdown(false, false); } catch (_) {}
    }
    gameServer = null;
    // WebSocketTransport.shutdown() already closes its attached HTTP server.
    // Calling httpServer.close() again races libuv's closing handles on Windows.
    httpServer = null;
    hosted = false;
    tunnelUrl = "";
    await stopSkinUploadTunnel();
    modTransfer.cleanup();
    emit("stopped", {});
  } finally {
    closing = false;
  }
}

async function leaveRoom() {
  pendingOffers.clear();
  // Let stopHost() own the full host teardown. It sets closing before
  // leaving the local client, preventing onLeave from starting a second
  // concurrent shutdown.
  if (hosted) {
    await stopHost();
    return;
  }

  if (room) {
    const oldRoom = room;
    room = null;
    try { await oldRoom.leave(); } catch (_) {}
    await stopSkinUploadTunnel();
    modTransfer.cleanup();
  }
  client = null;
  emit("stopped", {});
}

async function handleCommand(command) {
  const cmd = String(command?.cmd || "").toLowerCase();
  switch (cmd) {
    case "host":
      await startLocalHost(command);
      break;
    case "join":
      await joinRemote(command);
      break;
    case "setskin":
      sendRoom("room:setSkin", {
        skin: Array.isArray(command.skin) ? command.skin : null,
        skinAsPlayer: !!command.skinAsPlayer
      });
      break;
    case "send":
      sendRoom("engine:event", command.packet || {});
      break;
    case "loaded":
      sendRoom("room:loaded");
      break;
    case "matchready":
      sendRoom("room:matchReady");
      break;
    case "ready":
      sendRoom("room:ready", { ready: !!command.ready });
      break;
    case "chat":
      sendRoom("room:chat", { message: command.message || "" });
      break;
    case "roomsettings":
      sendRoom("room:settings", command.settings || {});
      break;
    case "setside":
      sendRoom("room:setSide", { side: command.side });
      break;
    case "gamebananasearch": {
      const result = await gameBanana.search(command.query || "", command.page || 1);
      emit("gamebananaSearchResults", result);
      break;
    }
    case "gamebananadownload":
      await gameBanana.download(command.id);
      break;    case "preparestage":
      if (!hosted || !room) throw new Error("Solo el host puede sincronizar stages.");
      if (!validModFolder(String(command.folder || ""))) throw new Error("Carpeta de stage mod no v├ílida.");
      if (!/^[A-Za-z0-9_-]{1,80}$/.test(String(command.stage || ""))) throw new Error("Nombre de stage no v├ílido.");
      if (!tunnelUrl) throw new Error("El t├║nel p├║blico todav├¡a no est├í listo.");
      await modTransfer.prepare(
        String(command.folder),
        tunnelUrl,
        room,
        command.displayName || ("Stage: " + command.stage),
        "stage",
        { stage: String(command.stage) }
      );
      break;    case "clearsong":
      sendRoom("room:clearSong");
      break;
    case "modtransferstart":
      if (!hosted || !validModFolder(String(command.folder || "")) || !/^[a-f0-9]{32}$/.test(String(command.transferId || ""))) throw new Error("Invalid test mod transfer start.");
      sendRoom("room:modTransferStart", { folder: command.folder, transferId: command.transferId });
      break;
    case "prepareskinmod":
      if (!room) throw new Error("No hay una sala online activa.");
      if (!validModFolder(String(command.folder || ""))) throw new Error("Carpeta de skin mod no válida.");
      try {
        const publicAddress = await ensureSkinUploadTunnel(command);
        await modTransfer.prepare(
          String(command.folder || ""),
          publicAddress,
          room,
          command.displayName || command.folder,
          "skin"
        );
      } catch (error) {
        emit("skinModTransferError", {
          folder: String(command.folder || ""),
          message: String(error?.message || error)
        });
        throw error;
      }
      break;
    case "preparemod":
      if (!hosted) throw new Error("Solo el host puede transmitir mods.");
      if (!tunnelUrl) throw new Error("El túnel público todavía no está listo.");
      try {
        await modTransfer.prepare(String(command.folder || ""), tunnelUrl, room, command.displayName || command.folder);
      } catch (error) {
        emit("modTransferError", { folder: String(command.folder || ""), message: String(error?.message || error) });
        throw error;
      }
      break;
    case "respondoffer":
      await respondToOffer(command);
      break;
    case "selectsong":
      sendRoom("room:selectSong", command.song || {});
      break;
    case "start":
      sendRoom("room:start");
      break;
    case "end":
      sendRoom("room:end");
      break;
    case "stop":
    case "leave":
      await leaveRoom();
      break;
    case "shutdown":
      await leaveRoom();
      input.close();
      process.exitCode = 0;
      break;
    case "ping":
      emit("pong", { connected: !!room, hosted, roomId: room?.roomId || null });
      break;
    default:
      throw new Error("Comando online desconocido: " + cmd);
  }
}

const input = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
input.on("line", async (line) => {
  if (!line.trim()) return;
  try {
    const command = JSON.parse(line);
    await handleCommand(command);
  } catch (error) {
    emit("error", { message: error?.stack || error?.message || String(error) });
  }
});

process.on("SIGINT", () => {
  void leaveRoom().finally(() => {
    input.close();
    process.exitCode = 0;
  });
});
process.on("SIGTERM", () => {
  void leaveRoom().finally(() => {
    input.close();
    process.exitCode = 0;
  });
});
emit("ready", { service: "RustEngine-FNF player-hosted online bridge", maxPlayers: MAX_PLAYERS });


